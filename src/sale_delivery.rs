//! Invitation and document delivery. The foreground command and background
//! worker compete for one durable attempt. Never repeat an uncertain POST.
use crate::{
    active_sale_connect::{channels, contact, link, COMPLETE},
    active_sale_crypto as crypto,
    active_sale_delivery::{self as delivery, Message, Topic},
    active_sale_http::{aad, t},
    business_http::query,
};
use content::{balance, outcome, Outcome};
use futures_util::{stream, StreamExt};
use kepler_identity::sha256_hex;
use serde_json::Value;
use worker::{D1Database, Env, Result};

pub(crate) mod content;
mod messenger;
pub(crate) use messenger::{handles,serve};

pub(crate) async fn request_key(db:&D1Database,attempt:&str)->Result<String>{
    let row=query(db,"SELECT request FROM kb_delivery_retry WHERE attempt=?1 ORDER BY seq DESC LIMIT 1",&[attempt])?
      .first::<Value>(None).await?;
    Ok(row.as_ref().map(|r|t(r,"request")).unwrap_or(attempt).to_owned())
}

/// The caller has already authenticated the challenge, reserved the rate-limit
/// slot and selected the original booking contact. No channel fallback.
pub(crate) async fn send_code(
    env: &Env, org: &str, channel: &str, contact: &Value, code: &str, attempt: &str,
) -> Result<bool> {
    if !matches!(channel, "sms" | "email") || code.len()!=6 ||
        !code.bytes().all(|b| b.is_ascii_digit()) || attempt.len()!=36 {
        return Ok(false);
    }
    let Some(cfg) = delivery::config(env,org) else { return Ok(false) };
    let text = format!("iUmrah. Код доступа к поездке {code}. Никому его не сообщайте.");
    let msg = Message { topic: Topic::Code, subject: "iUmrah — код доступа к поездке", text: &text };
    let sent = delivery::send(env,&cfg,channel,contact,msg,attempt).await;
    Ok(matches!(sent.state,"accepted" | "delivered"))
}

pub(crate) async fn invitation(
    env:&Env, cfg:&Value, channel:&str, contact:&Value, url:&str, attempt:&str, sale:&Value,
) -> Outcome {
    let Some(amount) = balance(sale) else {return outcome("blocked",String::new())};
    let text = match channel {
        // Legacy explicitly configured templates stay usable until the company
        // has approved the new balance-bearing template and enabled background.
        "sms" if cfg["background"]!=true => format!("iumrah: места зарезервированы. Подключение: {url}"),
        "sms" => format!("iUmrah. Места зарезервированы. {amount} Ваша поездка {url}"),
        "email" => {
            let title = t(sale,"title");
            let title = if title.chars().count()<=120 && title.chars().all(|c|
                c.is_alphanumeric() || " -–—()«»".contains(c)) { title } else { "Умра" };
            let date=sale["start_day"].as_i64().and_then(|d| d.checked_mul(86400))
                .and_then(|s| chrono::DateTime::from_timestamp(s,0))
                .map(|dt| dt.format("%d.%m.%Y").to_string()).unwrap_or_default();
            let party=sale["party"].as_i64().unwrap_or_default();
            format!("Места в группе «{title}» зарезервированы. Выезд {date}. Участников в бронировании — {party}.\n\n{amount}\nСуммы указаны на момент отправки. Статус билетов и отелей проверяйте отдельно.\n\nОткройте поездку в iUmrah\n{url}\n\nСсылка действует 48 часов с момента создания. Не пересылайте её посторонним.")
        },
        "whatsapp" => url.to_owned(),
        _ => return outcome("blocked",String::new()),
    };
    let msg = Message {topic:Topic::Invitation,subject:"iUmrah — бронирование создано",text:&text};
    delivery::send(env,cfg,channel,contact,msg,attempt).await
}

async fn defer(db:&D1Database, attempt:&str, document:bool) -> Result<()> {
    let sql = if document {
        "UPDATE kb_connect_job SET state='blocked',changed=unixepoch(),due=unixepoch()+300
         WHERE attempt=?1 AND topic='document' AND state IN ('pending','blocked')"
    } else {
        "UPDATE kb_connect_delivery SET state='blocked',changed=unixepoch()
         WHERE attempt=?1 AND state IN ('pending','blocked')"
    };
    query(db,sql,&[attempt])?.run().await?;
    Ok(())
}

async fn run(db:&D1Database, env:&Env, cfg:&Value, row:Value) -> Result<()> {
    let attempt=t(&row,"attempt");
    let channel=t(&row,"channel");
    let document=row["topic"]=="document";
    let topic=if document {Topic::Document} else {Topic::Invitation};
    if row["state"]=="sending" {
        // A crash may have happened after acceptance but before the D1 write.
        let sql=if document {
            "UPDATE kb_connect_job SET state='unknown',changed=unixepoch() WHERE attempt=?1
             AND topic='document' AND state='sending' AND changed<=unixepoch()-60"
        } else {
            "UPDATE kb_connect_delivery SET state='unknown',changed=unixepoch() WHERE attempt=?1
             AND state='sending' AND changed<=unixepoch()-60"
        };
        query(db,sql,&[attempt])?.run().await?;
        return Ok(());
    }
    if matches!(t(&row,"state"),"accepted"|"unknown") {
        let id=t(&row,"provider_id");
        let lease=query(db,include_str!("sale_delivery/probe.sql"),&[attempt,id])?
            .first::<Value>(None).await?;
        if lease.is_some() {
            if let Some(state)=delivery::status(env,channel,id).await {
                let sql=if document {
                    "UPDATE kb_connect_job SET state=?3,changed=unixepoch() WHERE attempt=?1
                     AND topic='document' AND provider_id=?2 AND state IN ('accepted','unknown')"
                } else {
                    "UPDATE kb_connect_delivery SET state=?3,changed=unixepoch() WHERE attempt=?1
                     AND provider_id=?2 AND state IN ('accepted','unknown')"
                };
                query(db,sql,&[attempt,id,state])?.run().await?;
            }
        }
        return Ok(());
    }
    if !delivery::usable(env,cfg,channel,topic) {
        return defer(db,attempt,document).await;
    }
    let Some(c)=contact(env,&row).await.filter(|v| channels(v).contains(&channel)) else {
        return defer(db,attempt,document).await;
    };
    let invite=t(&row,"invite");
    let token=crypto::open(env,&aad(&row,&format!("connect:{invite}")),t(&row,"token_cipher")).await;
    let Some(url)=token.filter(|tkn| sha256_hex(tkn)==t(&row,"token_hash")).and_then(|tkn| link(&tkn)) else {
        return defer(db,attempt,document).await;
    };
    let sql=if document {include_str!("sale_delivery/claim_doc.sql")}
        else {include_str!("sale_delivery/claim_invite.sql")};
    let guard=[attempt,&row["revision"].to_string(),&row["cash_paid"].to_string(),
        t(&row,"contact"),t(&row,"token_hash")];
    if query(db,sql,&guard)?.first::<Value>(None).await?.is_none() {return Ok(());}
    let key=request_key(db,attempt).await?;
    if document {
        let text=format!("iUmrah. Документы поездки обновлены. Откройте поездку {url}");
        let msg=Message { topic, subject:"iUmrah — документы поездки обновлены",text:&text };
        let sent=delivery::send(env,cfg,channel,&c,msg,&key).await;
        let sql="UPDATE kb_connect_job SET state=?2,provider_id=NULLIF(?3,''),changed=unixepoch(),
         due=unixepoch()+60 WHERE attempt=?1 AND topic='document' AND state='sending'";
        query(db,sql,&[attempt,sent.state,&sent.id])?.run().await?;
    } else {
        let sent=invitation(env,cfg,channel,&c,&url,&key,&row).await;
        query(db,COMPLETE,&[t(&row,"org"),t(&row,"sale"),invite,attempt,sent.state,&sent.id])?
            .run().await?;
    }
    Ok(())
}

/// Bounded per tick. Fetch only explicitly enabled organizations. Individual
/// failures cannot starve the other channels or cancel outbound requests.
pub(crate) async fn tick(db:&D1Database, env:&Env) -> Result<()> {
    db.prepare("DELETE FROM kb_wa_receipt WHERE rowid IN
      (SELECT rowid FROM kb_wa_receipt WHERE created<=unixepoch()-120 LIMIT 200)").run().await?;
    db.prepare("DELETE FROM kb_telegram_link WHERE rowid IN (SELECT l.rowid FROM kb_telegram_link l
        JOIN kb_connect_invite i ON i.org=l.org AND i.sale=l.sale AND i.id=l.invite
        WHERE l.valid_until<=unixepoch() OR i.expires<=unixepoch() LIMIT 200)").run().await?;
    let Some(cfg)=delivery::settings(env).filter(|s| s["background"]==true) else {return Ok(())};
    let orgs=cfg["orgs"].to_string();
    let jobs=query(db,include_str!("sale_delivery/due.sql"),&[&orgs])?
        .all().await?.results::<Value>()?;
    let extra=query(db,include_str!("sale_delivery/messenger_due.sql"),&[&orgs])?
        .all().await?.results::<Value>()?;
    let result=stream::iter(jobs.into_iter().chain(extra).map(|job|async {
        if matches!(t(&job,"channel"),"whatsapp"|"telegram") { messenger::run(db,env,&cfg,job).await }
        else { run(db,env,&cfg,job).await }
    }))
        .buffer_unordered(4).collect::<Vec<_>>().await;
    for r in result {r?;}
    Ok(())
}

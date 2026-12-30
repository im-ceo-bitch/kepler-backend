use super::*;

fn keys(v: &Value, allowed: &[&str]) -> bool {
    v.as_object().is_some_and(|o| {
        o.keys()
            .all(|k| k == "expectedRevision" || allowed.contains(&k.as_str()))
    })
}
fn text(v: &Value, k: &str, max: usize) -> bool {
    v[k].as_str().is_some_and(|s| {
        s.chars().count() <= max
            && !s
                .chars()
                .any(|c| c.is_control() && !(matches!(k, "program" | "issue") && c == '\n'))
    })
}
fn normalized(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
impl Trip<'_> {
    async fn save(&self, sql: &str, params: &[&str]) -> Result<Response> {
        let Some(row) = self.scoped(sql, params)?.first::<Value>(None).await? else {
            return conflict();
        };
        let revision = row["issuedRevision"].as_i64().unwrap_or(self.revision + 1);
        output(json!({"ok":true,"revision":revision}))
    }
    async fn edit_group(&self, group: &str, v: &Value) -> Result<Response> {
        if self.mode != "manager" {
            return forbidden();
        }
        if !uuid(group)
            || !keys(
                v,
                &[
                    "bus",
                    "meeting",
                    "meetingAt",
                    "program",
                    "guideName",
                    "guidePhone",
                    "guideConsent",
                ],
            )
            || !SCHEDULE
                .iter()
                .all(|k| text(v, k, if *k == "program" { 1800 } else { 100 }))
            || (!v["meetingAt"].is_null() && t(v, "meeting").trim().is_empty())
            || !(v["meetingAt"].is_null()
                || v["meetingAt"]
                    .as_i64()
                    .is_some_and(|n| (1..=8_640_000_000).contains(&n)))
        {
            return invalid();
        }
        let phone = t(v, "guidePhone").trim();
        let contact = !phone.is_empty() || !t(v, "guideName").trim().is_empty();
        if (contact && v["guideConsent"] != true) || (!phone.is_empty() && !valid_phone(phone)) {
            return invalid();
        }
        let group = group.to_ascii_lowercase();
        let mut fields = json!({"meetingAt":v["meetingAt"]});
        for k in SCHEDULE {
            fields[k] = json!(t(v, k).trim());
        }
        let key = group_key(self.org(), self.dep(), &group);
        let Some(cipher) = vault::seal(self.env, &key, &fields.to_string()).await else {
            return unavailable();
        };
        self.save(
            include_str!("group.sql"),
            &[&group, &cipher, if contact { "1" } else { "0" }],
        )
        .await
    }
    async fn assign(&self, sale: &str, slot: &str, v: &Value) -> Result<Response> {
        let group = t(v, "groupID").to_ascii_lowercase();
        if !keys(
            v,
            &[
                "groupID",
                "makkahHotel",
                "makkahRoom",
                "madinahHotel",
                "madinahRoom",
                "sharePhone",
            ],
        ) || !LODGING.iter().all(|k| text(v, k, 100))
            || !(v["groupID"].is_null() || uuid(&group))
            || (t(v, "makkahHotel").trim().is_empty() && !t(v, "makkahRoom").trim().is_empty())
            || (t(v, "madinahHotel").trim().is_empty() && !t(v, "madinahRoom").trim().is_empty())
            || !v["sharePhone"].is_boolean()
            || (group.is_empty() && v["sharePhone"] == true)
        {
            return invalid();
        }
        let mut fields = json!({});
        for k in LODGING {
            fields[k] = json!(t(v, k).trim());
        }
        let key = person_key(self.org(), self.dep(), sale, slot, "lodging");
        let Some(cipher) = vault::seal(self.env, &key, &fields.to_string()).await else {
            return unavailable();
        };
        self.save(
            include_str!("person.sql"),
            &[
                sale,
                slot,
                &group,
                &cipher,
                if v["sharePhone"] == true { "1" } else { "0" },
            ],
        )
        .await
    }
    async fn check(&self, sale: &str, slot: &str, row: &Value, v: &Value) -> Result<Response> {
        let attendance = t(v, "attendance");
        if !keys(v, &["attendance", "issue"])
            || !matches!(attendance, "unknown" | "present" | "absent")
            || !text(v, "issue", 300)
        {
            return invalid();
        }
        let key = person_key(self.org(), self.dep(), sale, slot, "issue");
        let issue = t(v, "issue").trim();
        let blob = if let Some(existing) = row["issue"].as_str() {
            let Some(previous) = vault::open(self.env, &key, existing).await else {
                return unavailable();
            };
            if previous == issue {
                existing.to_owned()
            } else if self.mode == "guide" {
                return conflict();
            } else if issue.is_empty() {
                String::new()
            } else if let Some(cipher) = vault::seal(self.env, &key, issue).await {
                cipher
            } else {
                return unavailable();
            }
        } else if issue.is_empty() {
            String::new()
        } else if let Some(cipher) = vault::seal(self.env, &key, issue).await {
            cipher
        } else {
            return unavailable();
        };
        self.save(include_str!("check.sql"), &[sale, slot, attendance, &blob])
            .await
    }
    async fn publish(
        &self,
        sale: &str,
        slot: &str,
        kind: &str,
        row: &Value,
        v: &Value,
    ) -> Result<Response> {
        if !supported(kind)
            || !keys(v, &["name", "verified", "pages"])
            || v["verified"] != true
            || !text(v, "name", 201)
        {
            return invalid();
        }
        let Some((name, verified)) = identity(self.env, row).await else {
            return unavailable();
        };
        // This is an explicit human attestation against the confirmed form.
        // Accept spacing and case differences only, never partial or fuzzy names.
        if !verified || normalized(&name) != normalized(t(v, "name")) {
            return fail(422, "NAME_MISMATCH");
        }
        let Some(images) = v["pages"]
            .as_array()
            .filter(|p| (1..=4).contains(&p.len()))
            .and_then(|p| {
                p.iter()
                    .map(|value| pdf::decode(value.as_str()?, pdf::MAX_PAGE))
                    .collect::<Option<Vec<_>>>()
            })
        else {
            return fail(422, "INVALID_DOCUMENT");
        };
        if images.iter().map(Vec::len).sum::<usize>() > 1_200_000 {
            return fail(422, "INVALID_DOCUMENT");
        }
        let Some(data) = pdf::build(&images) else {
            return fail(422, "INVALID_DOCUMENT");
        };
        // Replacing quarantined evidence first records a revocation. The
        // document version must include both clock ticks in its PDF binding.
        let existing = serde_json::from_str::<Vec<String>>(t(row, "existing")).unwrap_or_default();
        let version = self.revision + 1 + i64::from(existing.iter().any(|item| item == kind));
        let key = person_key(
            self.org(),
            self.dep(),
            sale,
            slot,
            &format!("document:{kind}:{version}"),
        );
        let Some(cipher) = vault::seal_pdf(self.env, &key, &data).await else {
            return unavailable();
        };
        self.save(
            include_str!("issue.sql"),
            &[
                sale,
                slot,
                kind,
                &images.len().to_string(),
                &cipher,
                t(row, "data"),
            ],
        )
        .await
    }
    pub(super) async fn write(&self, rest: &[&str], v: &Value) -> Result<Response> {
        if let ["group", group] = rest {
            return self.edit_group(group, v).await;
        }
        let [method, raw, slot, tail @ ..] = rest else {
            return missing();
        };
        if self.mode == "guide" && *method != "check"
            || self.mode == "operator" && *method == "check"
        {
            return forbidden();
        }
        if !uuid(raw) || !matches!(slot.parse::<i64>(), Ok(1..=20)) || slot.starts_with(['0', '+'])
        {
            return missing();
        }
        let sale = raw.to_ascii_lowercase();
        let Some(row) = self.target(&sale, slot).await? else {
            return missing();
        };
        match (*method, tail) {
            ("person", []) => self.assign(&sale, slot, v).await,
            ("check", []) => self.check(&sale, slot, &row, v).await,
            ("document", [kind]) => self.publish(&sale, slot, kind, &row, v).await,
            ("document", [kind, "revoke"]) if supported(kind) && keys(v, &["version"]) => {
                let Some(version) = v["version"].as_i64().filter(|n| *n > 0) else {
                    return invalid();
                };
                self.save(
                    include_str!("revoke.sql"),
                    &[&sale, slot, kind, &version.to_string()],
                )
                .await
            }
            _ => missing(),
        }
    }
}

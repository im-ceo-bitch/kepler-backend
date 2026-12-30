//! Deterministic selection from published, normalized flight and hotel offers.
use super::*;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::collections::BTreeMap;
pub fn origin_city(code: &str) -> Option<&'static str> {
    Some(match code {
        "TAS" => "Tashkent",
        "SKD" => "Samarkand",
        "FEG" => "Fergana",
        "NMA" => "Namangan",
        "UGC" => "Urgench",
        "BHK" => "Bukhara",
        "NCU" => "Nukus",
        "TMJ" => "Termez",
        "KSQ" => "Karshi",
        "AZN" => "Andijan",
        _ => return None,
    })
}
fn public(f: &Value) -> Value {
    json!({"origin":f["origin"],"destination":f["destination"],"airline":f["airline"],"airlineCode":f["airline_code"],"flightNumber":f["flight_number"],"departureAt":f["departure_at"],"arrivalAt":f["arrival_at"],"durationMinutes":f["duration_minutes"],"stops":f["stops"],"cabinClass":f["cabin_class"]})
}
pub struct Plan<'a> {
    pub flights: &'a [Value],
    pub hotels: &'a [Value],
    pub origin: &'a str,
    pub hotel_first: bool,
    pub base_url: &'a str,
    pub now: i64,
    pub quote: fn(&Value) -> Option<Value>,
    pub identifier: fn(&Value) -> String,
}
fn city(h: &Value) -> Option<&'static str> {
    crate::city(text(h, "city"))
}
fn stars(h: &Value) -> u64 {
    h["stars"]
        .as_u64()
        .filter(|s| (1..=5).contains(s))
        .unwrap_or(3)
}
fn day_of(f: &Value) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text(f, "departure_at").get(..10)?, "%Y-%m-%d").ok()
}
struct Pair<'a> {
    out: &'a Value,
    back: &'a Value,
    leg: &'a Value,
    gap: u32,
    fare: f64,
}
fn triple(keys: &[u32], med: bool) -> Option<[u32; 3]> {
    let targets = if med { [5, 8, 11] } else { [3, 7, 10] };
    let mut selected = None;
    for (i, &a) in keys.iter().enumerate() {
        for (j, &b) in keys.iter().enumerate().skip(i + 1) {
            for &c in keys.iter().skip(j + 1) {
                let score =
                    a.abs_diff(targets[0]) + b.abs_diff(targets[1]) + c.abs_diff(targets[2]);
                selected = Some(selected.map_or((score, c, [a, b, c]), |old| {
                    std::cmp::min(old, (score, c, [a, b, c]))
                }));
            }
        }
    }
    selected.map(|(_, _, v)| v)
}
impl Plan<'_> {
    fn nearest(&self, which: &str, target: u64) -> Option<&Value> {
        self.hotels
            .iter()
            .filter(|h| city(h) == Some(which))
            .min_by_key(|h| {
                let name = text(h, "name").to_lowercase();
                let preferred = !self.hotel_first
                    && if which == "Madinah" {
                        name.contains("mihrab")
                    } else if target == 4 {
                        name.contains("shohada") || name.contains("shuhada")
                    } else {
                        name.contains("nawazi")
                    };
                (!preferred, stars(h).abs_diff(target))
            })
    }
    fn packages<'a>(&'a self, out: &'a Value) -> BTreeMap<u32, Pair<'a>> {
        let mut choices = BTreeMap::<u32, Pair<'_>>::new();
        let first = &out["outbound"];
        let Some(start) = day_of(first) else {
            return choices;
        };
        let dest = text(first, "destination");
        if !matches!(dest, "JED" | "MED") || first["origin"] != self.origin {
            return choices;
        }
        let paired = out["inbound"].is_object();
        if paired && self.hotel_first {
            return choices;
        }
        for back in self.flights {
            if paired && out["id"] != back["id"] || !paired && !back["inbound"].is_null() {
                continue;
            }
            let last = if paired {
                &back["inbound"]
            } else {
                &back["outbound"]
            };
            let from = text(last, "origin");
            if !matches!(from, "JED" | "MED")
                || (last["destination"] != self.origin && last["destination"] != "TAS")
            {
                continue;
            }
            let Some(end) = day_of(last) else { continue };
            let gap = (end - start).num_days();
            if self.hotel_first {
                if !(if dest == "MED" { 4 } else { 2 }..=14).contains(&gap) {
                    continue;
                }
            } else if !(4..=15).contains(&gap)
                && !(dest == "JED" && from == "JED" && (2..=3).contains(&gap))
            {
                continue;
            }
            let fare = out["fare"].as_f64().unwrap_or_default()
                + if paired {
                    0.
                } else {
                    back["fare"].as_f64().unwrap_or_default()
                };
            if fare <= 0. || !fare.is_finite() {
                continue;
            }
            let gap = gap as u32;
            if choices.get(&gap).is_none_or(|p| {
                (p.leg["destination"] != self.origin, p.fare)
                    > (last["destination"] != self.origin, fare)
            }) {
                choices.insert(
                    gap,
                    Pair {
                        out,
                        back,
                        leg: last,
                        gap,
                        fare,
                    },
                );
            }
        }
        choices
    }
    fn offer(&self, p: &Pair, anchor: Option<(&Value, usize)>) -> Option<Value> {
        let gap = p.gap;
        let first = &p.out["outbound"];
        let med = anchor.is_some_and(|(h, _)| city(h) == Some("Madinah"));
        let dn = if self.hotel_first {
            if med || gap >= 4 {
                2.min(gap.saturating_sub(2).max(1))
            } else {
                0
            }
        } else if gap >= 4 {
            gap * 42 / 100
        } else {
            0
        };
        let target = anchor.map_or(if dn == 0 { 4 } else { 3 }, |(h, _)| stars(h));
        let tier = match target {
            5 => "luxury",
            4 => "comfort",
            _ => "standard",
        };
        let mk = anchor
            .filter(|_| !med)
            .map(|a| a.0)
            .or_else(|| self.nearest("Makkah", target))?;
        let md = if dn > 0 {
            Some(
                anchor
                    .filter(|_| med)
                    .map(|a| a.0)
                    .or_else(|| self.nearest("Madinah", target))?,
            )
        } else {
            None
        };
        let main = anchor.map_or(mk, |a| a.0);
        let second = if med { Some(mk) } else { md };
        let cost =
            |hotel: &Value, n| crate::resolve_cost(hotel, text(hotel, "id"), None, n, true).ok();
        let mut input = json!({"tier":tier,"tripType":"roundTrip","includeMadinah":dn>0,"travelers":{"adults":2,"children":0,"infants":0,"rooms":1},"haramainTicketCount":0,"includeHaramainTrain":false,"journeyFare":{"currency":"USD","fareScope":"perPassenger","amount":p.fare},"makkahHotel":cost(mk,gap-dn)?});
        if let Some(h) = md {
            input["madinahHotel"] = cost(h, dn)?
        }
        let mut v = (self.quote)(&input)?;
        let origin = self.origin;
        let out = text(p.out, "id");
        let back = text(p.back, "id");
        let provider = if out == back {
            format!("curated:{out}")
        } else {
            format!("curated:{out}+{back}")
        };
        const SEGMENT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_');
        let encode = |v: &str| utf8_percent_encode(v, SEGMENT).to_string();
        let photos = serde_json::from_str::<Vec<String>>(text(main, "images"))
            .unwrap_or_default()
            .iter()
            .take(8)
            .map(|id| {
                format!(
                    "{}/api/catalog/hotels/{}/images/{}",
                    self.base_url,
                    encode(text(main, "id")),
                    encode(id)
                )
            })
            .collect::<Vec<_>>();
        let route = format!(
            "{} → {} + {} → {}",
            origin,
            text(first, "destination"),
            text(p.leg, "origin"),
            text(p.leg, "destination")
        );
        let meta = json!({"entryMode":if self.hotel_first{"hotel-first"}else{"flight-first"},"status":"ready","originCode":origin,"originCity":origin_city(origin)?,"destinationCode":first["destination"],"tier":tier,"kind":if dn>0{"makkah-madinah"}else{"makkah-only"},"startDate":day_of(first)?.to_string(),"endDate":day_of(p.leg)?.to_string(),"totalDays":gap+u32::from(!self.hotel_first),"totalNights":gap,"madinahNights":dn,"makkahNights":gap-dn,"outbound":public(first),"inbound":public(p.leg),"providerItineraryId":provider,"outboundOfferId":out,"inboundOfferId":back,"imageUrl":photos.first().map(String::as_str).unwrap_or_default(),"hotelImages":photos,"hotelName":main["name"],"hotelSecondaryName":second.map(|h|&h["name"]),"hotelStars":main["stars"],"hotelRating":main["rating"],"hotelReviewCount":main["review_count"],"hotelCity":city(main)?,"makkahHotelId":mk["id"],"madinahHotelId":md.map(|h|&h["id"]),"routeSummary":route});
        v.as_object_mut()?.extend(meta.as_object()?.clone());
        if let Some((h, index)) = anchor {
            v["hotelFirstVariant"] = json!(["short", "balanced", "extended"][index]);
            v["hotelFirstVariantIndex"] = json!(index);
            v["hotelFirstEngineVersion"] = json!(8);
            v["hotelFirstVariantMinDays"] = json!(gap);
            v["hotelFirstVariantMaxDays"] = json!(gap);
            v["hotelFirstAnchorCity"] = json!(city(h)?);
            v["hotelFirstAnchorHotelId"] = h["id"].clone();
        }
        v["id"] = json!((self.identifier)(&v));
        snapshot(&v, self.now)
    }
    pub fn build(&self) -> Vec<Value> {
        let mut all = Vec::new();
        let mut cities = std::collections::BTreeSet::new();
        for out in self.flights {
            if out["outbound"]["origin"] != self.origin {
                continue;
            }
            let med = out["outbound"]["destination"] == "MED";
            if self.hotel_first && cities.contains(&med) {
                continue;
            }
            let choices = self.packages(out);
            if self.hotel_first {
                let Some(gaps) = triple(&choices.keys().copied().collect::<Vec<_>>(), med) else {
                    continue;
                };
                let before = all.len();
                for h in self
                    .hotels
                    .iter()
                    .filter(|h| city(h) == Some(if med { "Madinah" } else { "Makkah" }))
                {
                    let set: Option<Vec<_>> = gaps
                        .iter()
                        .enumerate()
                        .map(|(index, g)| self.offer(&choices[g], Some((h, index))))
                        .collect();
                    if let Some(items) = set {
                        all.extend(items)
                    }
                    if all.len() >= 498 {
                        break;
                    }
                }
                if all.len() > before {
                    cities.insert(med);
                }
            } else {
                all.extend(
                    choices
                        .values()
                        .filter_map(|p| self.offer(p, None))
                        .take(500 - all.len()),
                );
            }
            if all.len() >= 498 {
                break;
            }
        }
        all
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn flight(o: &str, d: &str, day: u32) -> Value {
        let dt = format!("2032-05-{day:02}");
        json!({"id":format!("f{day}"),"fare":100.0,"outbound":{"origin":o,"destination":d,"departure_at":format!("{dt}T10:30:00Z"),"arrival_at":format!("{dt}T16:30:00Z"),"airline":"UZ","airline_code":"HY","flight_number":"HY123","duration_minutes":360,"stops":0,"cabin_class":"economy"}})
    }
    #[test]
    fn regional_shortage_can_return_to_tashkent() {
        let mut flights = [
            flight("SKD", "JED", 1),
            flight("JED", "TAS", 4),
            flight("JED", "SKD", 4),
        ];
        flights[2]["fare"] = json!(200.0);
        let mut p = Plan {
            flights: &flights,
            hotels: &[],
            origin: "SKD",
            hotel_first: false,
            base_url: "https://example.invalid",
            now: 0,
            quote: |_| None,
            identifier: |_| String::new(),
        };
        assert_eq!(p.packages(&flights[0])[&3].leg["destination"], "SKD");
        p.flights = &flights[..2];
        assert_eq!(p.packages(&flights[0])[&3].leg["destination"], "TAS");
    }
    #[test]
    fn whole_triples_and_repricing() {
        let opts = [
            flight("TAS", "JED", 1),
            flight("JED", "TAS", 4),
            flight("MED", "TAS", 8),
            flight("JED", "TAS", 11),
        ];
        let hotels = [
            json!({"id":"m","name":"Mecca","city":"Makkah","stars":4,"override_nightly_usd":50,"images":"[\"cover\"]"}),
            json!({"id":"d","name":"Medina","city":"Madinah","stars":5,"override_nightly_usd":60}),
        ];
        let mut p = Plan {
            flights: &opts,
            hotels: &hotels,
            origin: "TAS",
            hotel_first: true,
            base_url: "https://unit.invalid",
            now: 0,
            quote: |i| {
                assert_eq!(i["journeyFare"]["amount"], 200.0);
                Some(
                    json!({"currency":"USD","isEstimated":true,"pricePerPerson":700.0,"totalPackagePrice":1400.0,"private":"drop"}),
                )
            },
            identifier: |v| format!("{:010}", v["totalNights"].as_u64().unwrap()),
        };
        let values = p.build();
        assert_eq!(values.len(), 3);
        assert_eq!(values[2]["hotelFirstVariant"], "extended");
        assert_eq!(values[0]["kind"], "makkah-only");
        assert_eq!(values[1]["madinahNights"], 2);
        assert!(values[1].get("private").is_none());
        p.flights = &opts[..3];
        assert!(p.build().is_empty());
        p.hotel_first = false;
        let values = p.build();
        assert_eq!(values.len(), 2);
        assert_eq!(values[1]["totalDays"], 8);
    }
}

use kepler_flight::*;
use serde_json::Value;
fn fixtures()->Value{serde_json::from_str(include_str!("../../../tests/fixtures/flight-parity.json")).unwrap()}
fn strv<'a>(v:&'a Value,key:&str)->&'a str{v[key].as_str().unwrap()}
#[test]
fn flight_details(){for case in fixtures()["details"].as_array().unwrap(){let q=&case["query"];let q=DetailQuery::parse(strv(q,"number"),strv(q,"date"),strv(q,"origin"),strv(q,"destination"),strv(q,"time")).unwrap();let actual=matching_detail(&case["payload"],&q,case["now"].as_i64().unwrap());let expected=(!case["expected"].is_null()).then(||case["expected"].clone());assert_eq!(actual,expected,"{}",case["name"]);}}
#[test]
fn expiry(){for case in fixtures()["expiry"].as_array().unwrap(){assert_eq!(flight_expired(&case["value"],case["now"].as_i64().unwrap()),case["expected"].as_bool().unwrap(),"{}",case["name"]);}}
#[test]
fn identity(){for case in fixtures()["identity"].as_array().unwrap(){let result=normalize_identity(&case["raw"],strv(case,"provider"));if let Some(error)=case["error"].as_str(){assert_eq!(result,Err(error),"{}",case["name"]);}else{assert_eq!(result.unwrap(),case["expected"],"{}",case["name"]);}}}
#[test]
fn freshness(){for case in fixtures()["freshness"].as_array().unwrap(){assert_eq!(public_offer_fresh(&case["offer"],case["now"].as_i64().unwrap()),case["expected"].as_bool().unwrap());}}
#[test]
fn anomalies(){for case in fixtures()["anomalies"].as_array().unwrap(){assert_eq!(price_anomaly(case["current"].as_f64(),case["next"].as_f64().unwrap()),case["expected"].as_bool().unwrap());}}
#[test]
fn input_validation(){assert_eq!(DetailQuery::parse(" hy-335 ","2026-11-12","tas","jed","09:30").unwrap().provider_url(),"https://aerodatabox.p.rapidapi.com/flights/number/HY335/2026-11-12?dateLocalRole=Departure&withLocation=true");for (n,d,o,a,t) in [("HY/335","2026-11-12","TAS","JED","09:30"),("HY335","2026-02-30","TAS","JED","09:30"),("HY335","2026-11-12","TAS","TAS","09:30"),("HY335","2026-11-12","TAS","JED","24:30"),("HY335","2026-11-12","TAS","JED","09:60")]{assert!(DetailQuery::parse(n,d,o,a,t).is_none());}}
#[test]
fn fares(){for case in fixtures()["fare"].as_array().unwrap(){let result=normalize_offer(&case["raw"],strv(case,"provider"),strv(case,"now"));if let Some(error)=case["error"].as_str(){assert_eq!(result,Err(error),"{}",case["name"]);}else{assert_eq!(result.unwrap(),case["expected"],"{}",case["name"]);}}}
#[test]
fn cooldowns(){for case in fixtures()["cooldown"].as_array().unwrap(){let headers:Vec<(String,String)>=serde_json::from_value(case["headers"].clone()).unwrap();assert_eq!(provider_cooldown(case["status"].as_u64().unwrap() as u16,&headers,case["now"].as_i64().unwrap()),case["expected"].as_u64().unwrap());}}
#[test]
fn recommendations(){for case in fixtures()["recommendations"].as_array().unwrap(){let actual=public_recommendation(&case["row"],case["now"].as_i64().unwrap());let expected=(!case["expected"].is_null()).then(||case["expected"].clone());assert_eq!(actual,expected,"{}",case["name"]);if let Some(v)=actual{assert!(v.get("price").is_none());assert!(v.get("total_fare").is_none());assert!(v["outbound"].get("price").is_none());}}}

use kepler_flight::{calendar_response,resolve_selection,storefront_board,CalendarQuery};
use serde_json::{json,Value};
use std::collections::BTreeMap;
const NOW:&str="2026-12-15T12:00:00.000Z";
const MS:i64=1797336000000;
fn leg(o:&str,d:&str,dep:&str,arr:&str)->Value{json!({"airline":"Fixture","flight_number":"HY335","airline_code":"HY","origin":o,"destination":d,"departure_at":dep,"arrival_at":arr,"duration_minutes":360,"stops":0,"cabin_class":"economy"})}
fn row(id:&str,legs:Vec<Value>,per:f64)->Value{
 let itinerary=json!({"id":id,"observed_at":NOW,"price":{"amount":per,"currency":"USD","status":"unverified"},"legs":legs});
 json!({"id":id,"outbound_date":"2099-01-01","outbound_origin":legs[0]["origin"],"published":1,"currency":"USD","cabin_class":"economy","per_traveler_fare":per,"total_fare":per,"traveler_count":1,"priority":100,"observed_at":NOW,"itinerary_json":itinerary.to_string()})
}
fn legs()->(Value,Value){(leg("TAS","MED","2099-01-01T10:00:00+05:00","2099-01-01T14:00:00+03:00"),leg("JED","TAS","2099-01-08T10:00:00+03:00","2099-01-08T18:00:00+05:00"))}
fn params()->BTreeMap<String,String>{[("outbound_origin","TAS"),("outbound_destination","MED"),("adults","2"),("from","2099-01-01"),("to","2099-01-31")].into_iter().map(|(a,b)|(a.into(),b.into())).collect()}
#[test]fn calendar_validation(){let mut p=params();assert_eq!(CalendarQuery::parse(&p).unwrap().signature,"a2-c0-s0-l0");p.insert("infants_on_lap".into(),"3".into());assert!(CalendarQuery::parse(&p).is_none());let mut p=params();p.insert("to".into(),"2101-01-01".into());assert!(CalendarQuery::parse(&p).is_none());}
#[test]fn calendar_merges_minima(){let q=CalendarQuery::parse(&params()).unwrap();let auto=json!({"outbound_date":"2099-01-01","min_total_fare":300,"min_per_traveler_fare":150,"currency":"USD"});let mut c=auto.clone();c["min_per_traveler_fare"]=json!(100);c["min_total_fare"]=json!(200);c["itinerary_json"]=json!("{}");let result=calendar_response(&q,vec![auto],vec![c],MS,NOW);assert_eq!(result["prices"][0]["min_total_fare"],200);assert_eq!(result["observations"].as_array().unwrap().len(),2);assert!(result["prices"][0].get("itinerary_json").is_none());}
#[test]fn resolve_and_filter(){let (a,b)=legs();let r=row("pair",vec![a,b],250.0);let mut p=json!({"completeID":"pair","travelerCount":2,"origin":"TAS","outboundDestination":"MED","returnOrigin":"JED","returnDestination":"TAS"});let result=resolve_selection(&p,std::slice::from_ref(&r),MS,NOW).unwrap();assert_eq!(result["totalFare"].as_f64(),Some(500.0));p["returnOrigin"]=json!("MED");assert_eq!(resolve_selection(&p,std::slice::from_ref(&r),MS,NOW),Err((409,"CURATED_ROUTE_MISMATCH")));p["returnOrigin"]=json!("JED");let mut hidden=r;hidden["published"]=json!(0);assert_eq!(resolve_selection(&p,&[hidden],MS,NOW),Err((404,"CURATED_FLIGHT_NOT_FOUND")));}
#[test]fn storefront_pairs_and_combined(){let (a,b)=legs();let pair=row("pair",vec![a.clone(),b.clone()],250.0);let aa=row("a",vec![a],100.0);let bb=row("b",vec![b],90.0);let out=storefront_board(&[aa.clone(),bb.clone(),pair],"TAS",MS,NOW,true);assert_eq!(out["baseline"]["mode"],"published_open_jaw");assert_eq!(out["baseline"]["totalFareUsd"].as_f64(),Some(500.0));let out=storefront_board(&[aa,bb],"TAS",MS,NOW,false);assert_eq!(out["baseline"]["mode"],"combined_published_one_way");assert_eq!(out["baseline"]["totalFareUsd"].as_f64(),Some(380.0));assert!(out.get("catalogComplete").is_none());}

#[test]
fn calendar_keeps_cheapest_price_for_each_date() {
    let q = CalendarQuery::parse(&params()).unwrap();
    let observation = |date: &str, fare: i64| json!({
        "outbound_date": date, "min_total_fare": fare * 2,
        "min_per_traveler_fare": fare, "currency": "USD"
    });
    let rows = vec![
        observation("2099-01-01", 150),
        observation("2099-01-02", 190),
        observation("2099-01-01", 100),
        observation("2099-01-02", 210),
        observation("2099-01-01", 120),
    ];
    let result = calendar_response(&q, rows, vec![], MS, NOW);
    let prices = result["prices"].as_array().unwrap();
    assert_eq!(prices.len(), 2);
    assert_eq!(prices[0]["outbound_date"], "2099-01-01");
    assert_eq!(prices[0]["min_total_fare"], 200);
    assert_eq!(prices[1]["outbound_date"], "2099-01-02");
    assert_eq!(prices[1]["min_total_fare"], 380);
    assert_eq!(result["observations"].as_array().unwrap().len(), 5);
}

//! The booking database is private. Only family_projection::project may
//! produce detail fields from these internal rows.
use super::*;
use std::collections::HashMap;

pub(super) use kepler_package::family_projection::project;

// Pull only the scalar columns and the subtrees needed by the projector.
// In particular, never select contacts, profiles, credentials, documents,
// rooms, free-text event notes, ticket references or internal costs.
pub(super) const FIELDS: &str = "id,upper(status) status,start_date,end_date,
    origin_code,outbound_destination,return_origin,total_cents,makkah_hotel,madinah_hotel,
    CASE WHEN json_valid(payload_json) AND length(payload_json)<=1048576 THEN
        coalesce(json_extract(payload_json,'$.booking.selection.makkahHotelId'),
                 json_extract(payload_json,'$.selection.makkahHotelId'))
    END AS makkah_catalog_id,
    CASE WHEN json_valid(payload_json) AND length(payload_json)<=1048576 THEN
        coalesce(json_extract(payload_json,'$.booking.selection.madinahHotelId'),
                 json_extract(payload_json,'$.selection.madinahHotelId'))
    END AS madinah_catalog_id,
    CASE WHEN json_valid(payload_json) AND length(payload_json)<=1048576 THEN
        json_object(
            'outbound',json_extract(payload_json,'$.booking.generatorTrace.outbound'),
            'inbound',json_extract(payload_json,'$.booking.generatorTrace.inbound'),
            'stay',json_extract(payload_json,'$.booking.stay'),
            'customization',json_extract(payload_json,'$.booking.customization'),
            'services',json_extract(payload_json,'$.booking.includedServices'),
            'pricing',json_extract(payload_json,'$.booking.tripSummary')
        )
    END AS nested_data,
    CASE WHEN json_valid(payload_json) AND length(payload_json)<=1048576 AND json_type(payload_json,'$.booking') IS NULL THEN
        json_object(
            'outbound',json_extract(payload_json,'$.generatorTrace.outbound'),
            'inbound',json_extract(payload_json,'$.generatorTrace.inbound'),
            'stay',json_extract(payload_json,'$.stay'),
            'customization',json_extract(payload_json,'$.customization'),
            'services',json_extract(payload_json,'$.includedServices'),
            'pricing',json_extract(payload_json,'$.tripSummary')
        )
    END AS snapshot_data";

/// Never use booking notes or carrier descriptions as trip events. Verified
/// schedules override the quoted leg without blending two different flights.
pub(super) async fn attach_flights(c: &Context, data: &mut [Value]) -> Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    places::attach_hotels(c, data).await?;
    let ids: Vec<_> = data.iter().map(|row| field(row, "id")).collect();
    let sql = "SELECT booking_id,direction,flight_number AS flightNumber,airline_name AS airline,
       departure_airport_iata AS origin,arrival_airport_iata AS destination,
       scheduled_departure_utc AS departureAt,scheduled_arrival_utc AS arrivalAt,
       status,coalesce(nullif(last_checked_at,''),verified_at) AS updatedAt,
       f.observed_at AS observedAt,f.changed_at AS changedAt
       FROM trip_flights LEFT JOIN family_flight_updates_v4 f USING(booking_id,direction)
       WHERE booking_id IN (SELECT value FROM json_each(?1))
       AND direction IN ('outbound','return') AND julianday(verified_at) IS NOT NULL";
    let mut verified = HashMap::new();
    for row in rows(&c.db, sql, &[s(&json!(ids).to_string())]).await? {
        let key = if field(&row, "direction") == "return" {
            "inbound"
        } else {
            "outbound"
        };
        let legs = verified
            .entry(text(&row, "booking_id"))
            .or_insert_with(|| json!({}));
        legs[key] = row;
    }
    // Same operator-confirmed hotel pickup as checkout. Never infer a transfer
    // time from a flight, hotel name or the existence of an add-on.
    let pickup_sql = "SELECT i.booking_id,i.date_local,t.time_local
       FROM booking_itinerary_items i JOIN booking_itinerary_times_v3 t
          ON t.booking_id=i.booking_id AND t.item_id=i.id
       WHERE i.booking_id IN (SELECT value FROM json_each(?1))
         AND i.id=i.booking_id||'-hotel-transfer'
         AND EXISTS(SELECT 1 FROM booking_operations_audit_v3 a
            WHERE a.booking_id=i.booking_id AND a.action='itinerary_saved')";
    let mut transfers = HashMap::new();
    for pickup in rows(&c.db, pickup_sql, &[s(&json!(ids).to_string())]).await? {
        transfers.insert(text(&pickup, "booking_id"), pickup);
    }
    for row in data {
        if let Some(pickup) = transfers.remove(field(row, "id")) {
            let date = field(&pickup, "date_local");
            let time = field(&pickup, "time_local");
            if date >= field(row, "start_date") && date <= field(row, "end_date") && time.len() == 5
            {
                row["transferAt"] = json!(format!("{date}T{time}:00+03:00"));
            }
        }
        if let Some(legs) = verified.remove(field(row, "id")) {
            row["verified"] = legs;
        }
    }
    Ok(())
}

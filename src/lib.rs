//! Stages 05–06 candidate: isolated hotel and package migration.
pub mod bindings;
#[cfg(target_arch="wasm32")]
mod client_runtime;
#[cfg(target_arch="wasm32")]
mod package_admin;
#[cfg(target_arch="wasm32")]
mod flight_admin;
#[cfg(target_arch="wasm32")]
mod hotel_report;
#[cfg(target_arch="wasm32")]
mod client_delivery;
#[cfg(any(target_arch="wasm32",test))]
mod flight_retention;
#[cfg(target_arch = "wasm32")]
mod client_booking_http;
#[cfg(target_arch = "wasm32")]
mod client_wallet_http;
#[cfg(target_arch = "wasm32")]
mod saved_offers_http;
#[cfg(target_arch = "wasm32")]
mod client_integrations_http;
#[cfg(target_arch = "wasm32")]
mod storefront_packages_http;
#[cfg(target_arch = "wasm32")]
mod trip_security_http;
#[cfg(target_arch = "wasm32")]
mod client_package_http;
#[cfg(target_arch = "wasm32")]
mod guest_contact_http;
#[cfg(target_arch = "wasm32")]
mod booking_checkout_http;
#[cfg(target_arch = "wasm32")]
mod client_care_http;

pub mod chat_paging;
pub mod notification_sound;
pub mod public_services;
#[cfg(target_arch = "wasm32")]
mod public_services_http;
#[cfg(target_arch = "wasm32")]
pub mod chat_incremental;
#[cfg(target_arch = "wasm32")]
pub mod storage;
#[cfg(target_arch = "wasm32")]
mod identity_http;
#[cfg(target_arch = "wasm32")]
mod hotel_account_http;
#[cfg(target_arch = "wasm32")]
mod hotel_booking_account;
#[cfg(target_arch = "wasm32")]
mod hotel_trip_http;
#[cfg(target_arch = "wasm32")]
mod hotel_account_delete;
#[cfg(target_arch = "wasm32")]
mod oauth_http;
#[cfg(target_arch = "wasm32")]
mod web_account_http;
#[cfg(target_arch = "wasm32")]
mod account_links_http;
#[cfg(target_arch = "wasm32")]
mod device_registration_http;
#[cfg(target_arch = "wasm32")]
mod login;
#[cfg(target_arch = "wasm32")]
mod otp_login_http;
#[cfg(target_arch = "wasm32")]
mod registration_http;
#[cfg(target_arch = "wasm32")]
mod booking_phone_http;
#[cfg(target_arch = "wasm32")]
mod booking_share_http;
#[cfg(target_arch = "wasm32")]
mod family_http;
#[cfg(target_arch = "wasm32")]
mod booking_session_http;
#[cfg(target_arch = "wasm32")]
pub mod booking_identity;
#[cfg(target_arch = "wasm32")]
mod primary_recovery_http;
#[cfg(target_arch = "wasm32")]
mod staff_login_http;
#[cfg(target_arch = "wasm32")]
mod business_http;
#[cfg(target_arch = "wasm32")]
mod staff_inbox;
#[cfg(target_arch = "wasm32")]
mod organization_http;
#[cfg(target_arch = "wasm32")]
mod native_business_release;
#[cfg(target_arch = "wasm32")]
mod company_onboarding_http;
#[cfg(target_arch = "wasm32")]
mod agency_partners;
#[cfg(target_arch = "wasm32")]
mod supplier_proof;
#[cfg(target_arch = "wasm32")]
mod suppliers;
#[cfg(any(target_arch = "wasm32",test))]
mod supply;
#[cfg(any(target_arch = "wasm32",test))]
mod collection;
#[cfg(any(target_arch = "wasm32",test))]
mod fulfillment;
#[cfg(any(target_arch = "wasm32",test))]
mod payables;
#[cfg(any(target_arch = "wasm32",test))]
mod departure_ops;
#[cfg(any(target_arch = "wasm32",test))]
mod finance_command;
#[cfg(target_arch = "wasm32")]
mod finance_http;
#[cfg(target_arch = "wasm32")]
mod departure_close;
#[cfg(target_arch = "wasm32")]
mod operations;
#[cfg(target_arch="wasm32")]
mod gateway;
#[cfg(target_arch = "wasm32")]
mod staff_recovery_http;
#[cfg(target_arch = "wasm32")]
mod public_identity_http;
#[cfg(target_arch = "wasm32")]
mod security_http;
#[cfg(target_arch = "wasm32")]
mod credential_http;
#[cfg(target_arch = "wasm32")]
mod recovery_http;
#[cfg(target_arch = "wasm32")]
mod contact_http;
#[cfg(target_arch = "wasm32")]
mod contact_delivery;
#[cfg(target_arch = "wasm32")]
mod flight_http;
#[cfg(target_arch = "wasm32")]
mod flight_search_http;
#[cfg(target_arch = "wasm32")]
mod aviasales_http;
#[cfg(target_arch = "wasm32")]
mod flight_catalog_http;
#[cfg(target_arch = "wasm32")]
mod flight_hub_http;
#[cfg(target_arch = "wasm32")]
mod aero_provider;
#[cfg(target_arch = "wasm32")]
mod hotel_http;
#[cfg(target_arch = "wasm32")]
mod package_http;
#[cfg(target_arch = "wasm32")]
mod quote_gateway_http;
#[cfg(target_arch = "wasm32")]
mod quote_http;
#[cfg(target_arch = "wasm32")]
mod nuitee_quote_http;
#[cfg(target_arch = "wasm32")]
mod smart_data_http;
#[cfg(target_arch = "wasm32")]
mod care_http;
#[cfg(target_arch = "wasm32")]
mod booking_recovery_http;
#[cfg(target_arch = "wasm32")]
mod itinerary_http;
#[cfg(target_arch = "wasm32")]
mod booking_control_http;
#[cfg(target_arch = "wasm32")]
mod storefront_assets;

pub mod operator_boundary;
#[cfg(target_arch = "wasm32")]
mod operator_boundary_http;
#[cfg(target_arch = "wasm32")]
mod operator_planning_http;
#[cfg(target_arch = "wasm32")]
mod active_sale_http;
#[cfg(any(target_arch = "wasm32", test))]
mod active_sandbox;
#[cfg(target_arch = "wasm32")]
mod sale_workspace;
#[cfg(target_arch = "wasm32")]
mod sale_inventory;
#[cfg(target_arch = "wasm32")]
mod sale_portal;
#[cfg(target_arch = "wasm32")]
mod sale_privacy;
#[cfg(target_arch="wasm32")]
mod sale_delivery;
#[cfg(target_arch="wasm32")]
mod journey_ops;
#[cfg(target_arch="wasm32")]
mod trip_access;
#[cfg(target_arch = "wasm32")]
mod active_sale_crypto;
#[cfg(any(target_arch = "wasm32",test))]
mod active_sale_pdf;
#[cfg(target_arch = "wasm32")]
mod active_sale_connect;
#[cfg(target_arch = "wasm32")]
mod active_sale_delivery;
#[cfg(target_arch = "wasm32")]
mod active_sale_pay;
#[cfg(any(target_arch = "wasm32",test))]
mod active_sale_payment_projection;

use kepler_routing::{classify, Route};
use serde_json::{json, Value};

pub const STAGE: u8 = 6;
pub const PRODUCTION_READY: bool = false;
/// Non-secret Git commit identity, compiled into the Worker by Cargo in CI.
pub const BUILD_REVISION: &str = match option_env!("GITHUB_SHA") {
    Some(revision) => revision,
    None => "local",
};

#[derive(Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

fn reply(status: u16, body: Value) -> Reply {
    Reply { status, body }
}

/// Foundation routes. Identity routes use an explicit isolated fixture dispatcher.
pub fn handle(method: &str, path: &str) -> Reply {
    if !matches!(method, "GET" | "HEAD") {
        return reply(405, json!({"ok":false,"error":"METHOD_NOT_ALLOWED"}));
    }
    if path == "/__kepler/health" {
        return reply(
            200,
            json!({"ok":true,"service":"kepler-backend-preview","language":"rust",
                "stage":STAGE,"productionReady":PRODUCTION_READY,"kind":"hotel-package-preview","stageAccepted":false,"revision":BUILD_REVISION}),
        );
    }
    match classify(path) {
        Route::Root => reply(
            200,
            json!({"ok":true,"service":"iumrah-backend","apiVersion":1,"preview":true,
                "productionReady":PRODUCTION_READY}),
        ),
        Route::Health | Route::Cutover => reply(
            503,
            json!({"ok":false,"error":"MIGRATION_INCOMPLETE","productionReady":PRODUCTION_READY}),
        ),
        Route::Missing => reply(404, json!({"ok":false,"error":"NOT_FOUND"})),
        _ => reply(503, json!({"ok":false,"error":"MODULE_NOT_MIGRATED"})),
    }
}

#[cfg(target_arch = "wasm32")]
mod edge {
    use super::handle;
    use worker::{event, Context, Env, Method, Request, Response, Result};
    use kepler_identity::IdentityRoute;

    #[event(scheduled)]
    pub async fn maintain(_event:worker::ScheduledEvent,env:Env,_ctx:worker::ScheduleContext){
        if super::package_admin::configured(&env) { return; }
        if super::hotel_report::admin::configured(&env) {
            if super::hotel_report::admin::schedule(&_event,&env).await.is_err() {
                worker::console_error!("hotel imports unavailable");
            }
            return;
        }
        if super::client_runtime::configured(&env) {
            super::client_runtime::schedule(&_event,&env).await;
            return;
        }
        if let Ok(db) = env.d1("HOTELS_DB") {
            if super::sale_privacy::sweep(&db).await.is_err() {
                worker::console_error!("scan retention failed");
            }
            if super::trip_access::expire(&db).await.is_err() {
                worker::console_error!("trip access cleanup failed");
            }
            if super::sale_delivery::tick(&db,&env).await.is_err() {
                worker::console_error!("trip delivery unavailable");
            }
        }
        if env.var("KEPLER_FLIGHT_RETENTION").is_ok_and(|v|v.to_string()=="staging-v1") {
            if super::flight_retention::run(&_event,&env).await.is_err() {
                worker::console_error!("flight retention failed");
            }
        }
        if super::gateway::tick(&env).await.is_err(){worker::console_error!("sandbox maintenance failed");}
    }
    #[event(fetch)]
    pub async fn main(req: Request, env: Env, _ctx: Context) -> Result<Response> {
        let method = req.method().to_string();
        let path = req.path();
        if super::package_admin::configured(&env) {
            return match super::package_admin::dispatch(req, &env).await {
                Ok(response) => Ok(response),
                Err(_) => super::client_booking_http::fail(503, "PACKAGE_ADMIN_UNAVAILABLE"),
            };
        }
        if super::hotel_report::admin::configured(&env) {
            return super::hotel_report::admin::dispatch(req,&env).await;
        }
        if let Some(response) = super::client_runtime::guard(&req,&env).await? {
            return Ok(response);
        }
        if !matches!(req.url()?.host_str(),Some("127.0.0.1"|"localhost"|"[::1]")) &&
            ["KEPLER_BUSINESS_FIXTURE_MODE","KEPLER_GATEWAY","KEPLER_IDENTITY_FIXTURE_MODE","KEPLER_BUSINESS_ONBOARDING_FIXTURE_MODE"].iter().any(|name| env.var(name).is_ok()) {
            let mut blocked=super::business_http::fail(503,"LOCAL_CONFIGURATION_ONLY")?;
            blocked.headers_mut().set("cache-control","no-store")?;
            return Ok(blocked);
        }
        if super::family_http::handles(&path) {
            return super::family_http::dispatch(req, &env, &_ctx).await;
        }
        if super::sale_delivery::handles(&path) {
            return super::sale_delivery::serve(req,&env).await;
        }
        if super::trip_access::handles(&path) {
            return super::trip_access::serve(req,&env).await;
        }
        if super::public_services_http::is_path(&path) {
            return super::public_services_http::dispatch(&req,&env).await;
        }
        if method=="GET" && super::storefront_assets::is_path(&path) {
            return super::storefront_assets::dispatch(&path);
        }

        // Customer binding or loopback only.
        let customer = super::client_booking_http::enabled(&req, &env);
        let reply = handle(&method, &path);
        let mut response = if path == "/__kepler/business-onboarding/health" {
            match super::native_business_release::readiness(&req,&env).await {
                Ok(response)=>response,
                Err(_)=>super::business_http::fail(503,"BUSINESS_SCHEMA_UNAVAILABLE")?,
            }
        } else if super::operator_boundary_http::handles(&path) {
            match super::operator_boundary_http::dispatch(req,&env).await {
                Ok(response)=>response,
                Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":"OPERATOR_VALIDATION_UNAVAILABLE"}))?.with_status(503),
            }
        } else if path.starts_with(super::gateway::ROOT) {
            match super::gateway::dispatch(req,&env).await {
                Ok(r)=>r,
                Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":"BRIDGE_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::native_business_release::auth_path(&path) {
            match super::native_business_release::auth(req,&env).await {
                Ok(response)=>response,
                Err(_)=>super::business_http::fail(503,"BUSINESS_IDENTITY_UNAVAILABLE")?,
            }
        } else if path.starts_with(super::organization_http::ROOT) {
            match super::organization_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"BUSINESS_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::staff_inbox::handles(&path) {
            match super::staff_inbox::dispatch(req,&env).await {
                Ok(r)=>r,
                Err(_)=>super::business_http::fail(503,"INBOX_UNAVAILABLE")?,
            }
        } else if path.starts_with(super::business_http::ROOT) {
            match super::business_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"BUSINESS_STORAGE_UNAVAILABLE"}))?.with_status(503),
            }
        } else if path == "/api/package/client/account/login" {
            match super::login::login(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if path == "/api/catalog/hotels/client/account/profile" && method == "DELETE" {
            match super::hotel_account_delete::dispatch(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if customer && super::client_package_http::is_path(&path) {
            match super::client_package_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "CLIENT_PACKAGE_UNAVAILABLE")?,
            }
        } else if customer && super::trip_security_http::is_path(&path) {
            match super::trip_security_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "TRIP_SECURITY_UNAVAILABLE")?,
            }
        } else if customer && super::storefront_packages_http::is_path(&path) {
            match super::storefront_packages_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "STOREFRONT_PACKAGES_UNAVAILABLE")?,
            }
        } else if customer && super::client_integrations_http::is_path(&path) {
            match super::client_integrations_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "CLIENT_INTEGRATIONS_UNAVAILABLE")?,
            }
        } else if customer && super::saved_offers_http::is_path(&path) {
            match super::saved_offers_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "SAVED_OFFERS_UNAVAILABLE")?,
            }
        } else if customer && super::client_wallet_http::is_path(&path) {
            match super::client_wallet_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "CLIENT_WALLET_UNAVAILABLE")?,
            }
        } else if customer && path == "/api/bookings" && method == "POST" {
            match super::client_booking_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "GUEST_BOOKING_UNAVAILABLE")?,
            }
        } else if customer && super::guest_contact_http::is_path(&path) {
            match super::guest_contact_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "GUEST_CONTACT_UNAVAILABLE")?,
            }
        } else if customer && super::booking_checkout_http::is_path(&path) {
            match super::booking_checkout_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "CHECKOUT_UNAVAILABLE")?,
            }
        } else if customer && super::client_care_http::is_path(&path) {
            match super::client_care_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => super::business_http::fail(503, "CLIENT_CARE_UNAVAILABLE")?,
            }
        } else if super::hotel_trip_http::is_path(&path) {
            match super::hotel_trip_http::dispatch(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::hotel_booking_account::is_path(&path) {
            match super::hotel_booking_account::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::hotel_account_http::handles(&path, &method) {
            match super::hotel_account_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::oauth_http::is_path(&path) {
            match super::oauth_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::web_account_http::is_path(&path) {
            match super::web_account_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"error":"ACCOUNT_SERVICE_UNAVAILABLE"}))?.with_status(503),
            }
        } else if path == "/api/auth/staff/login" {
            match super::staff_login_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"error":"IDENTITY_STORAGE_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::staff_recovery_http::is_path(&path) {
            match super::staff_recovery_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"STAFF_RECOVERY_DB_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::public_identity_http::is_path(&path) {
            match super::public_identity_http::dispatch(&req, &env).await {
                Ok(response) => response,
                Err(_) => { let mut r=Response::from_json(&serde_json::json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))?.with_status(503);r.headers_mut().set("referrer-policy","no-referrer")?;r },
            }
        } else if super::primary_recovery_http::is_path(&path) {
            match super::primary_recovery_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if path == "/api/package/client/account/booking-session" {
            match super::booking_session_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::booking_share_http::is_path(&path) {
            super::booking_share_http::dispatch(&req, &env).await?
        } else if super::booking_phone_http::is_path(&path) {
            match super::booking_phone_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::registration_http::is_path(&path) {
            match super::registration_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::otp_login_http::is_path(&path) {
            match super::otp_login_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::contact_http::is_path(&path) {
            match super::contact_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::recovery_http::is_path(&path) {
            match super::recovery_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::credential_http::is_path(&path) {
            match super::credential_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::account_links_http::is_path(&path) {
            match super::account_links_http::dispatch(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::device_registration_http::is_path(&path) {
            match super::device_registration_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::security_http::is_path(&path) {
            match super::security_http::dispatch(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"ACCOUNT_SECURITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::hotel_http::is_path(&path) {
            match super::hotel_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"HOTEL_PREVIEW_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::booking_control_http::is_path(&path,&method) {
            match super::booking_control_http::dispatch(req,&env).await {
                Ok(r)=>r, Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":"BOOKING_CONTROL_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::itinerary_http::is_path(&path) {
            match super::itinerary_http::dispatch(&req,&env).await {
                Ok(r)=>r,
                Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":"ITINERARY_PLAN_FAILED"}))?.with_status(500),
            }
        } else if super::booking_recovery_http::is_path(&path) {
            match super::booking_recovery_http::dispatch(req,&env).await {
                Ok(r)=>r,
                Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":"BOOKING_RECOVERY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::care_http::is_path(&path) {
            match super::care_http::dispatch(req,&env).await {
                Ok(r)=>r,
                Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":match method.as_str(){"GET"=>"CARE_REQUEST_LIST_FAILED","PATCH"=>"CARE_REQUEST_UPDATE_FAILED",_=>"CARE_REQUEST_CREATE_FAILED"}}))?.with_status(500),
            }
          } else if super::quote_http::is_path(&path) {
            match super::quote_http::dispatch(req,&env).await {
                Ok(r)=>r,
                Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":"PACKAGE_PREVIEW_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::quote_gateway_http::is_path(&path) {
            match super::quote_gateway_http::dispatch(req,&env).await {
                Ok(r)=>r,
                Err(_)=>Response::from_json(&serde_json::json!({"ok":false,"error":"QUOTE_COMMIT_FAILED"}))?.with_status(503),
            }
        } else if super::package_http::is_path(&path) {
            match super::package_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"PACKAGE_PREVIEW_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::aviasales_http::is_path(&path) {
            match super::aviasales_http::dispatch(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"AVIASALES_DATA_REQUEST_FAILED"}))?.with_status(502),
            }
        } else if path == "/api/package/flights/search" {
            match super::flight_search_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"FLIGHT_CATALOG_UNAVAILABLE"}))?.with_status(503),
            }
         } else if super::flight_hub_http::is_path(&path) {
            match super::flight_hub_http::dispatch(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"SERVER_ERROR"}))?.with_status(500),
            }
        } else if super::flight_catalog_http::is_path(&path) {
            match super::flight_catalog_http::dispatch(req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"FLIGHT_CATALOG_UNAVAILABLE"}))?.with_status(503),
            }
        } else if path == "/api/package/flights/detail" {
            match super::flight_http::detail(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"detail":null,"reason":"request_failed"}))?.with_status(503),
            }
        } else if path == "/api/package/flights/recommendations" {
            match super::flight_http::recommendations(&req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"FLIGHT_CATALOG_UNAVAILABLE"}))?.with_status(503),
            }
        } else if let Some(route) = IdentityRoute::resolve(&path) {
            match super::identity_http::dispatch(route, &req, &env).await {
                Ok(response) => response,
                Err(_) => Response::from_json(&serde_json::json!({"ok":false,"error":"IDENTITY_UNAVAILABLE"}))?.with_status(503),
            }
        } else if super::client_runtime::live(&env) {
            super::client_booking_http::fail(404,"CLIENT_ROUTE_UNHANDLED")?
        } else if req.method() == Method::Head {
            Response::empty()?.with_status(reply.status)
        } else {
            Response::from_json(&reply.body)?.with_status(reply.status)
        };
        let status = response.status_code();
        let headers = response.headers_mut();
        // Keep original headers for authenticated files and catalogue images.
        let media = status == 200 && headers.get("content-type")?.is_some_and(|kind|
            kind.starts_with("image/") || kind.starts_with("audio/") || kind.starts_with("video/")
            || kind.starts_with("application/vnd.apple.pkpass") || kind.starts_with("application/pdf") || kind.starts_with("application/octet-stream"));
        if !media && !path.starts_with("/telegram/") {
            headers.set("content-type", "application/json; charset=utf-8")?;
        }
        if !super::PRODUCTION_READY || !super::aviasales_http::is_path(&path) || status != 200 {
            headers.set("cache-control", "no-store")?;
        }
        headers.set("x-content-type-options", "nosniff")?;
        headers.set("x-robots-tag", "noindex, nofollow")?;
        headers.set("x-kepler-environment", if super::client_runtime::live(&env) {"rust-client"} else {"preview"})?;
        if status == 405 && headers.get("allow")?.is_none() && !super::operator_boundary_http::handles(&path) && !super::staff_inbox::handles(&path) && !path.starts_with(super::organization_http::ROOT) && !path.starts_with(super::business_http::ROOT) && IdentityRoute::resolve(&path).is_none() && path != "/api/package/client/account/login" && path != "/api/package/flights/detail" && path != "/api/package/flights/recommendations" && !super::hotel_trip_http::is_path(&path) && !super::hotel_booking_account::is_path(&path) && !super::hotel_account_http::handles(&path, &method) && !super::oauth_http::is_path(&path) && !super::web_account_http::is_path(&path) && !super::account_links_http::is_path(&path) && !super::aviasales_http::is_path(&path) && path != "/api/package/flights/search" && !super::device_registration_http::is_path(&path) && !super::security_http::is_path(&path) && !super::credential_http::is_path(&path) && !super::flight_hub_http::is_path(&path) && !super::flight_catalog_http::is_path(&path) && path != "/api/auth/staff/login" && !super::staff_recovery_http::is_path(&path) && !super::public_identity_http::is_path(&path) && !super::primary_recovery_http::is_path(&path) && path != "/api/package/client/account/booking-session" && !super::booking_share_http::is_path(&path) && !super::booking_phone_http::is_path(&path) && !super::registration_http::is_path(&path) && !super::otp_login_http::is_path(&path) && !super::contact_http::is_path(&path) && !super::recovery_http::is_path(&path) && !super::hotel_http::is_path(&path) && !super::package_http::is_path(&path) && !super::booking_control_http::is_path(&path,&method) {
            headers.set("allow", "GET, HEAD")?;
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_not_production() {
        let r = handle("GET", "/__kepler/health");
        assert_eq!(r.status, 200);
        assert_eq!(r.body["productionReady"].as_bool(), Some(false));
        assert_eq!(r.body["revision"].as_str(), Some(BUILD_REVISION));
        assert_eq!(r.body["stage"].as_u64(), Some(u64::from(STAGE)));
        assert_eq!(handle("GET", "/__iumrah/health").status, 503);
        assert_eq!(handle("GET", "/__iumrah/cutover").status, 503);
    }

    #[test]
    fn no_business_operation_can_execute() {
        for path in ["/api/bookings", "/api/package/quote", "/api/admin/hotels", "/v1"] {
            assert_eq!(handle("GET", path).status, 503);
            for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
                assert_eq!(handle(method, path).status, 405);
            }
        }
    }

    #[test]
    fn unknown_routes_remain_unknown() {
        assert_eq!(handle("GET", "/api/accounting").status, 404);
        assert_eq!(handle("HEAD", "/").status, 200);
        assert_eq!(handle("POST", "/").status, 405);
    }
}

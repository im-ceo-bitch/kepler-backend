// Local test adapter. Do not deploy this file.
extern crate self as kepler_identity;
extern crate self as worker;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use sha2::Digest;
use std::io::{self, Write};
use std::process::{Command, Stdio};
pub fn sha256_hex(input: &str) -> String {
    format!("{:x}", sha2::Sha256::digest(input.as_bytes()))
}
#[derive(Debug)]
pub enum Error {
    RustError(String),
}
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub struct Request(pub String, pub Vec<u8>);
impl Request {
    pub fn method(&self) -> String {
        self.0.clone()
    }
    pub fn headers(&self) -> Headers {
        Headers
    }
    pub async fn bytes(&mut self) -> Result<Vec<u8>> {
        Ok(std::mem::take(&mut self.1))
    }
}
pub struct Headers;
impl Headers {
    pub fn get(&self, _: &str) -> Result<Option<String>> {
        Ok(None)
    }
}
#[derive(Debug)]
pub struct Response(pub Value, pub u16);
impl Response {
    pub fn from_json<T: Serialize>(t: &T) -> Result<Self> {
        Ok(Self(serde_json::to_value(t).unwrap(), 200))
    }
}
fn decode<T>(v: serde_json::Result<T>) -> Result<T> {
    v.map_err(|e| Error::RustError(e.to_string()))
}
pub struct D1Database;
#[derive(Serialize)]
pub struct D1PreparedStatement(String, Vec<String>);
#[derive(Debug)]
pub struct D1Result(Vec<Value>);
impl D1Result {
    pub fn results<T: DeserializeOwned>(&self) -> Result<Vec<T>> {
        self.0
            .iter()
            .map(|row| decode(serde_json::from_value(row.clone())))
            .collect()
    }
}
impl D1Database {
    pub async fn batch(&self, statements: Vec<D1PreparedStatement>) -> Result<Vec<D1Result>> {
        let mut p = Command::new("python3")
            .args(["-B", "d1.py"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        p.stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&statements).unwrap())
            .unwrap();
        let out = p.wait_with_output().unwrap();
        if !out.status.success() {
            return Err(Error::RustError("D1 execution failed".into()));
        }
        let result: Vec<Vec<Value>> = decode(serde_json::from_slice(&out.stdout))?;
        Ok(result.into_iter().map(D1Result).collect())
    }
}
impl D1PreparedStatement {
    pub async fn all(self) -> Result<D1Result> {
        Ok(D1Database.batch(vec![self]).await?.remove(0))
    }
    pub async fn first<T: DeserializeOwned>(self, _: Option<&str>) -> Result<Option<T>> {
        Ok(self.all().await?.results()?.into_iter().next())
    }
}
pub mod business_http {
    use super::*;
    pub fn query(_: &D1Database, sql: &str, args: &[&str]) -> Result<D1PreparedStatement> {
        Ok(D1PreparedStatement(
            sql.to_owned(),
            args.iter().map(|v| v.to_string()).collect(),
        ))
    }
    pub fn fail(status: u16, code: &str) -> Result<Response> {
        Ok(Response(json!({"ok":false,"error":code}), status))
    }
}
pub mod sale_workspace {
    use super::*;
    pub(crate) async fn clock(db: &D1Database, args: &[&str]) -> Result<Option<Value>> {
        business_http::query(db, include_str!("sale_workspace/clock.sql"), args)?
            .first::<Value>(None).await
    }
}
pub mod active_sale_http {
    use super::*;
    pub(crate) fn output(v: Value) -> Result<Response> {
        Response::from_json(&v)
    }
}
#[rustfmt::skip]
#[allow(dead_code)]
mod active_sale_payment_projection;
#[rustfmt::skip]
mod finance_command;
#[rustfmt::skip]
mod finance_http;
fn main() {
    let input: Value = serde_json::from_reader(io::stdin()).unwrap();
    let v = |s: &str| input[s].as_str().unwrap();
    let parts: Vec<&str> = input["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    let req = Request(
        v("method").into(),
        serde_json::to_vec(&input["body"]).unwrap(),
    );
    match futures_executor::block_on(finance_http::dispatch(
        &D1Database,
        v("hash"),
        v("device"),
        v("org"),
        &parts,
        req,
    )) {
        Ok(r) => println!("{}", json!({"status":r.1,"data":r.0})),
        Err(e) => {
            eprintln!("{e:?}");
            std::process::exit(1)
        }
    }
}

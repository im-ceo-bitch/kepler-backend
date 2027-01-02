//! Independently call the unmodified native Kepler crate for each test vector.
use serde_json::{json, Value};
use std::io::{self, BufRead};

fn main() {
    for line in io::stdin().lock().lines() {
        let input: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let result = kepler_pricing::calculate(&input, true, "")
            .unwrap_or_else(|code| json!({"error": code}));
        println!("{result}");
    }
}

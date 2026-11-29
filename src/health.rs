//! Vault health, network part: breached passwords (Have I Been Pwned, k-anonymity: only the first 5 hex
//! characters of each SHA-1 leave the machine) and the sites that offer TOTP (2fa.directory, a public list).
//! Weak, reused and non-HTTPS checks need no network and live in ui/logic.js.
use crate::vault::Item;
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::collections::HashMap;

const HIBP: &str = "https://api.pwnedpasswords.com/range/";
const TFA_DIRECTORY: &str = "https://api.2fa.directory/v3/totp.json";

#[derive(Serialize)]
pub struct Report {
    breached: Option<HashMap<String, u64>>, // login id -> times seen in breaches; None if HIBP could not be reached
    totp_sites: Option<Vec<String>>,         // domains that offer TOTP; None if the directory could not be reached
}

/// `hibp` false: no request to Have I Been Pwned at all (setting turned off), `breached` stays None.
pub fn check(items: &[Item], hibp: bool) -> Report {
    let a = crate::api::agent();
    Report { breached: hibp.then(|| breached(&a, items).ok()).flatten(), totp_sites: totp_sites(&a).ok() }
}

fn breached(a: &ureq::Agent, items: &[Item]) -> Result<HashMap<String, u64>, ureq::Error> {
    let mut by_prefix: HashMap<String, Vec<(String, &str)>> = HashMap::new(); // prefix -> (rest of the hash, item id)
    for it in items.iter().filter(|i| i.kind == 1) {
        let Some(pw) = it.data.get("password") else { continue };
        let h: String = Sha1::digest(pw.as_bytes()).iter().map(|b| format!("{b:02X}")).collect();
        by_prefix.entry(h[..5].to_string()).or_default().push((h[5..].to_string(), &it.id));
    }
    let mut out = HashMap::new();
    // shortcut: one request per prefix, in sequence (a few seconds for hundreds of passwords); parallelize if it gets slow.
    for (prefix, wanted) in by_prefix {
        // padding: every answer has about the same size, so its length does not hint at the prefix either
        let body = a.get(format!("{HIBP}{prefix}")).header("Add-Padding", "true").call()?.body_mut().read_to_string()?;
        let seen = counts(&body);
        for (rest, id) in wanted {
            if let Some(&n) = seen.get(rest.as_str()).filter(|n| **n > 0) { out.insert(id.to_string(), n); }
        }
    }
    Ok(out)
}

/// "SUFFIX:COUNT" lines of a range answer; padding lines have a count of 0.
fn counts(body: &str) -> HashMap<&str, u64> {
    body.lines().filter_map(|l| { let (s, n) = l.trim().split_once(':')?; Some((s, n.parse().ok()?)) }).collect()
}

fn totp_sites(a: &ureq::Agent) -> Result<Vec<String>, ureq::Error> {
    let list: serde_json::Value = a.get(TFA_DIRECTORY).call()?.body_mut().read_json()?;
    // [["Name", {"domain": "x.com", "additional-domains": ["y.com"], …}], …]
    Ok(list.as_array().into_iter().flatten().filter_map(|e| e.get(1)).flat_map(|s| {
        let extra = s.get("additional-domains").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        s.get("domain").into_iter().chain(extra.iter()).filter_map(|d| d.as_str().map(str::to_lowercase)).collect::<Vec<_>>()
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_range_answer() {
        let c = counts("0018A45C4D1DEF81644B54AB7F969B88D65:10\r\n00D4F6E8FA6EECAD2A3AA415EEC418D38EC:0\r\nbad\n");
        assert_eq!(c.get("0018A45C4D1DEF81644B54AB7F969B88D65"), Some(&10));
        assert_eq!(c.get("00D4F6E8FA6EECAD2A3AA415EEC418D38EC"), Some(&0));
        assert_eq!(c.len(), 2);
    }
}

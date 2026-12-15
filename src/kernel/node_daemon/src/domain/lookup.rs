use std::time::Duration;

use cyfs_dns_provider::{
    DnsAnswer, DnsLookup, DnsLookupError, DnsLookupRef, DnsLookupResult, DnsRcode, DnsRecordData,
    RecordType, SystemDnsLookup,
};
use serde::Deserialize;

const ALI_DNS: &str = "https://dns.alidns.com/resolve";

pub(crate) fn domain_dns_lookup() -> DnsLookupRef {
    std::sync::Arc::new(DomainDnsLookup {
        http: reqwest::Client::new(),
        system: SystemDnsLookup::new(),
    })
}

struct DomainDnsLookup {
    http: reqwest::Client,
    system: DnsLookupRef,
}

#[async_trait::async_trait]
impl DnsLookup for DomainDnsLookup {
    async fn public(&self, name: &str, ty: RecordType) -> DnsLookupResult<DnsAnswer> {
        let name = dns_name(name);
        let result = async {
            self.http
                .get(ALI_DNS)
                .header(reqwest::header::ACCEPT, "application/dns-json")
                .query(&[("name", name.as_str()), ("type", &format!("{ty:?}"))])
                .timeout(Duration::from_secs(6))
                .send()
                .await?
                .error_for_status()?
                .json::<DohResponse>()
                .await
        }
        .await;
        let error = match result {
            Ok(response) => match response.into_answer() {
                Ok(answer) => return Ok(answer),
                Err(error) => error,
            },
            Err(error) => error.to_string(),
        };
        self.system.public(&name, ty).await.map_err(|fallback| {
            DnsLookupError::Failed(format!("{name} {ty:?}: {ALI_DNS}: {error}; {fallback}"))
        })
    }

    async fn direct(&self, server: &str, name: &str, ty: RecordType) -> DnsLookupResult<DnsAnswer> {
        self.system.direct(server, name, ty).await
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DohResponse {
    status: u16,
    #[serde(rename = "TC", default)]
    truncated: bool,
    #[serde(default)]
    answer: Vec<DohRecord>,
    #[serde(default)]
    authority: Vec<DohRecord>,
}

impl DohResponse {
    fn into_answer(self) -> Result<DnsAnswer, String> {
        if self.truncated {
            return Err("truncated response".to_string());
        }
        let rcode = match self.status {
            0 => DnsRcode::NoError,
            3 => DnsRcode::NxDomain,
            status => return Err(format!("DNS status {status}")),
        };
        let records = |items: Vec<DohRecord>| {
            items
                .into_iter()
                .filter_map(DohRecord::into_record)
                .collect()
        };
        Ok(DnsAnswer {
            rcode,
            answers: records(self.answer),
            authority: records(self.authority),
            authoritative: false,
        })
    }
}

#[derive(Deserialize)]
struct DohRecord {
    name: String,
    #[serde(rename = "type")]
    ty: u16,
    #[serde(rename = "TTL")]
    ttl: u32,
    data: String,
}

impl DohRecord {
    fn into_record(self) -> Option<DnsRecordData> {
        let ty = match self.ty {
            1 => RecordType::A,
            2 => RecordType::NS,
            5 => RecordType::CNAME,
            6 => RecordType::SOA,
            16 => RecordType::TXT,
            28 => RecordType::AAAA,
            257 => RecordType::CAA,
            _ => return None,
        };
        let data = self.data.trim();
        let value = match ty {
            RecordType::NS | RecordType::CNAME => dns_name(data),
            RecordType::TXT => serde_json::from_str(data).unwrap_or_else(|_| data.to_string()),
            _ => data.to_string(),
        };
        Some(DnsRecordData {
            name: dns_name(&self.name),
            ty,
            ttl: self.ttl,
            value,
        })
    }
}

fn dns_name(value: &str) -> String {
    value.trim().trim_end_matches('.').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alidns_keeps_delegation_and_negative_soa() {
        let parse = |body| {
            serde_json::from_str::<DohResponse>(body)
                .unwrap()
                .into_answer()
        };
        let delegation = parse(r#"{"Status":0,"Answer":[{"name":"Example.COM.","type":2,"TTL":60,"data":"NS1.Example.NET."}]}"#).unwrap();
        assert_eq!(delegation.answers[0].name, "example.com");
        assert_eq!(delegation.values(RecordType::NS), ["ns1.example.net"]);
        assert!(!delegation.authoritative);

        let missing = parse(r#"{"Status":3,"Authority":[{"name":"example.com.","type":6,"TTL":60,"data":"ns1.example.net. hostmaster.example.com. 1 2 3 4 5"}]}"#).unwrap();
        assert_eq!(missing.rcode, DnsRcode::NxDomain);
        assert_eq!(missing.authority[0].ty, RecordType::SOA);
        assert_eq!(missing.authority[0].name, "example.com");

        assert!(parse(r#"{"Status":2}"#).is_err());
        assert!(parse(r#"{"Status":0,"TC":true}"#).is_err());
    }
}

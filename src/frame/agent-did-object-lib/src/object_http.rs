use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use name_lib::{ActionInvocation, DIDDocumentTrait, DIDObjectCard, EncodedDocument, NSError};
use reqwest::{Client, Response, StatusCode};
use serde_json::Value;
use tokio::sync::{Mutex, OnceCell};
use url::{Origin, Url};

use crate::zone::{is_zone_url, ZoneAccess};

struct Gateway(SocketAddr);

impl reqwest::dns::Resolve for Gateway {
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let addresses: reqwest::dns::Addrs = Box::new(std::iter::once(self.0));
        Box::pin(std::future::ready(Ok(addresses)))
    }
}

fn builder() -> reqwest::ClientBuilder {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
}

async fn gateway_client(address: SocketAddr) -> Option<Client> {
    static GATEWAY: Mutex<Option<(SocketAddr, Client)>> = Mutex::const_new(None);
    let mut cached = GATEWAY.lock().await;
    if let Some((key, client)) = cached.as_ref() {
        if *key == address {
            return Some(client.clone());
        }
    }
    let client = builder()
        .https_only(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(1))
        .dns_resolver(Arc::new(Gateway(address)))
        .build()
        .ok()?;
    *cached = Some((address, client.clone()));
    Some(client)
}

pub(crate) struct ObjectHttp<'a> {
    zone: &'a dyn ZoneAccess,
    gateway: Option<(Origin, Client)>,
}

impl<'a> ObjectHttp<'a> {
    pub(crate) async fn new(zone: &'a dyn ZoneAccess, endpoint: &str) -> Self {
        let gateway = async {
            let target = Url::parse(endpoint).ok()?;
            if target.scheme() != "https" || !is_zone_url(zone, endpoint) {
                return None;
            }
            let address = zone.https_gateway(&target).await?;
            Some((target.origin(), gateway_client(address).await?))
        }
        .await;
        Self { zone, gateway }
    }

    pub(crate) async fn send(
        &mut self,
        url: &str,
        action: Option<&ActionInvocation>,
    ) -> Result<Response, reqwest::Error> {
        static STANDARD: OnceCell<Client> = OnceCell::const_new();
        let in_zone = is_zone_url(self.zone, url);
        let token = if in_zone {
            self.zone.session_token().await
        } else {
            None
        };
        let request = |client: &Client| {
            let request = match action {
                Some(body) => client.post(url).json(body),
                None => client.get(url),
            };
            match &token {
                Some(token) => request.bearer_auth(token),
                None => request,
            }
        };
        if let Some((origin, local)) = &self.gateway {
            if in_zone && Url::parse(url).is_ok_and(|u| u.origin() == *origin) {
                match request(local).send().await {
                    Err(err) if action.is_none() && err.is_connect() => self.gateway = None,
                    result => return result,
                }
            }
        }
        let standard = STANDARD
            .get_or_try_init(|| async { builder().build() })
            .await?;
        request(standard).send().await
    }

    async fn get(&mut self, url: &str) -> Result<Response, NSError> {
        self.send(url, None)
            .await
            .map_err(|e| NSError::Failed(e.without_url().to_string()))
    }

    pub(crate) async fn card(&mut self, endpoint: &str) -> Result<DIDObjectCard, NSError> {
        let response = self.get(&DIDObjectCard::default_card_url(endpoint)).await?;
        let status = response.status();
        let header = name_client::decode_declared_document_header(response.headers())?;
        let body = response.text().await.map_err(|_| NSError::InvalidData)?;
        check_status(status)?;
        decode_card(header, body.trim())
    }

    pub(crate) async fn json(&mut self, url: &str) -> Result<Value, NSError> {
        let response = self.get(url).await?;
        let status = response.status();
        let body = response.bytes().await.map_err(|_| NSError::InvalidData)?;
        check_status(status)?;
        serde_json::from_slice(&body).map_err(|_| NSError::InvalidData)
    }
}

fn check_status(status: StatusCode) -> Result<(), NSError> {
    match status {
        s if s.is_success() => Ok(()),
        StatusCode::NOT_FOUND => Err(NSError::NotFound("DID Object".into())),
        StatusCode::FORBIDDEN => Err(NSError::Forbid),
        StatusCode::GONE => Err(NSError::Disabled("DID Object disabled".into())),
        status => Err(NSError::Failed(format!("request returned HTTP {status}"))),
    }
}

fn decode_card(header: Option<EncodedDocument>, body: &str) -> Result<DIDObjectCard, NSError> {
    let content = if body.starts_with('{') {
        serde_json::from_str::<Value>(body)
            .ok()
            .filter(|v| {
                v["id"].as_str().is_some_and(|id| id.starts_with("did:"))
                    && v.get("service").is_some()
            })
            .map(EncodedDocument::JsonLd)
    } else if !body.contains('=') && name_client::validate_compact_jwt(body).is_ok() {
        Some(EncodedDocument::Jwt(body.into()))
    } else {
        None
    };
    let doc = match (header, content) {
        (Some(header), Some(body)) => {
            if header.clone().to_json_value()? != body.to_json_value()? {
                return Err(NSError::InvalidData);
            }
            header
        }
        (Some(doc), None) | (None, Some(doc)) => doc,
        (None, None) => return Err(NSError::NotFound("DID Object Card".into())),
    };
    let card = DIDObjectCard::decode(&doc, None)?;
    card.validate()?;
    Ok(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zone::tests::TestZone;
    use axum::{extract::Request, response::Redirect, routing::get, Router};
    use name_lib::DID;

    #[test]
    fn card_headers_must_agree_with_the_body_and_plain_text_can_fall_back() {
        let url = "https://app.zone.test/object";
        let card = DIDObjectCard::new(
            DID::new("web", "app.zone.test"),
            url,
            None,
            format!("{url}/profile"),
            Some("room"),
        );
        let mut content = serde_json::to_value(&card).unwrap();
        let header = Some(EncodedDocument::JsonLd(content.clone()));
        assert_eq!(decode_card(header.clone(), "page").unwrap(), card);
        assert_eq!(
            decode_card(header.clone(), &content.to_string()).unwrap(),
            card
        );
        content["id"] = "did:web:other.test".into();
        assert!(matches!(
            decode_card(header, &content.to_string()),
            Err(NSError::InvalidData)
        ));
        for body in ["VERSION=1.2.3", "{}", "<html>ordinary page</html>"] {
            assert!(matches!(decode_card(None, body), Err(NSError::NotFound(_))));
        }
    }

    #[tokio::test]
    async fn pooled_requests_never_inherit_a_session_or_follow_redirects() {
        let app = Router::new()
            .route("/redirect", get(|| async { Redirect::temporary("/token") }))
            .route(
                "/token",
                get(|req: Request| async move {
                    req.headers()
                        .get("authorization")
                        .map_or("absent", |_| "present")
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let target = format!("{origin}/token");
        for (gateway, expected) in [(Some(origin.clone()), "present"), (None, "absent")] {
            let zone = TestZone {
                origin: gateway,
                data_root: Default::default(),
            };
            let mut http = ObjectHttp::new(&zone, &target).await;
            let response = http.send(&target, None).await.unwrap();
            assert_eq!(response.text().await.unwrap(), expected);
            let response = http
                .send(&format!("{origin}/redirect"), None)
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
        }
    }
}

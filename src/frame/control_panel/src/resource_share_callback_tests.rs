use super::*;
use openssl::asn1::Asn1Time;
use openssl::hash::MessageDigest;
use openssl::pkey::PKey;
use openssl::rsa::Rsa;
use openssl::ssl::{NameType, SslAcceptor, SslMethod};
use openssl::x509::{extension::SubjectAlternativeName, X509NameBuilder, X509};
use std::io::{BufRead, BufReader, Read, Write};
use tokio::net::TcpListener;

const ZONE: &str = "home.example";
const APP: &str = "notes.home.example";

#[test]
fn only_the_default_gateway_handles_its_own_https_app_hosts_locally() {
    let key = serde_json::from_value(json!({
        "kty": "OKP", "crv": "Ed25519", "x": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    }))
    .unwrap();
    let mut zone =
        name_lib::ZoneDocument::new(DID::new("web", ZONE), DID::new("bns", "alice"), key);
    zone.hostname = "home.example.".into();
    assert_eq!(local_gateway_zone(&zone, "ood1"), None);
    zone.oods = vec!["$ood2".parse().unwrap(), "ood1".parse().unwrap()];
    assert_eq!(local_gateway_zone(&zone, "ood2"), None);
    assert_eq!(local_gateway_zone(&zone, "ood1").as_deref(), Some(ZONE));
    assert!(is_zone_app(
        &"https://notes.home.example".parse().unwrap(),
        ZONE
    ));
    for other in [
        "https://home.example",
        "https://notes.other.example",
        "https://notes.home.example.other",
        "https://notes.extra.home.example",
        "https://notes.home.example:8443",
        "http://notes.home.example",
    ] {
        assert!(!is_zone_app(&other.parse().unwrap(), ZONE), "{other}");
    }
}

fn app_tls() -> (SslAcceptor, reqwest::Certificate) {
    let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", APP).unwrap();
    let name = name.build();
    let mut cert = X509::builder().unwrap();
    cert.set_version(2).unwrap();
    cert.set_subject_name(&name).unwrap();
    cert.set_issuer_name(&name).unwrap();
    cert.set_pubkey(&key).unwrap();
    cert.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    cert.set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    let san = SubjectAlternativeName::new()
        .dns(APP)
        .build(&cert.x509v3_context(None, None))
        .unwrap();
    cert.append_extension(san).unwrap();
    cert.sign(&key, MessageDigest::sha256()).unwrap();
    let cert = cert.build();
    let mut tls = SslAcceptor::mozilla_intermediate(SslMethod::tls()).unwrap();
    tls.set_certificate(&cert).unwrap();
    tls.set_private_key(&key).unwrap();
    (
        tls.build(),
        reqwest::Certificate::from_der(&cert.to_der().unwrap()).unwrap(),
    )
}

async fn accept_socket(listener: TcpListener) -> std::net::TcpStream {
    let (stream, _) = listener.accept().await.unwrap();
    let stream = stream.into_std().unwrap();
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
}

async fn serve_one_connection(
    listener: TcpListener,
    tls: SslAcceptor,
    replies: &'static [(&str, &str)],
) {
    let stream = accept_socket(listener).await;
    tokio::task::spawn_blocking(move || {
        let mut socket = BufReader::new(tls.accept(stream).unwrap());
        assert_eq!(
            socket.get_ref().ssl().servername(NameType::HOST_NAME),
            Some(APP)
        );
        for (index, (status, response)) in replies.iter().enumerate() {
            let mut lines = socket.by_ref().lines().map(Result::unwrap);
            assert_eq!(
                lines.next().unwrap(),
                "POST /sdk/appservice/resource-share/callback HTTP/1.1"
            );
            let headers = lines
                .take_while(|line| !line.is_empty())
                .collect::<Vec<_>>();
            assert!(headers
                .iter()
                .any(|line| line.eq_ignore_ascii_case("Host: notes.home.example")));
            let mut body = [0; br#"{"operation":"resume"}"#.len()];
            socket.read_exact(&mut body).unwrap();
            assert_eq!(&body, br#"{"operation":"resume"}"#);
            let close = if index + 1 == replies.len() {
                "Connection: close\r\n"
            } else {
                ""
            };
            let response = format!(
                "HTTP/1.1 {status}\r\n{close}Content-Length: {}\r\n\r\n{response}",
                response.len()
            );
            socket.get_mut().write_all(response.as_bytes()).unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn gateway_requires_a_certificate_for_the_app_host() {
    let (tls, root) = app_tls();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let client = CallbackClients::builder(Some(listener.local_addr().unwrap()))
        .add_root_certificate(root)
        .build()
        .unwrap();
    let handshake = async {
        let stream = accept_socket(listener).await;
        tokio::task::spawn_blocking(move || assert!(tls.accept(stream).is_err()))
            .await
            .unwrap();
    };
    let post = client.post("https://other.home.example/").send();
    let ((), result) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(handshake, post)
    })
    .await
    .unwrap();
    assert!(result.unwrap_err().is_connect());
}

#[tokio::test]
async fn gateway_keeps_tls_identity_rechecks_grants_and_only_falls_back_on_connect_failure() {
    let (tls, root) = app_tls();
    let gateway = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let standard = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let clients = CallbackClients {
        gateway: Some((
            ZONE.into(),
            CallbackClients::builder(Some(gateway.local_addr().unwrap()))
                .add_root_certificate(root.clone())
                .build()
                .unwrap(),
        )),
        standard: CallbackClients::builder(None)
            .no_proxy()
            .resolve(APP, standard.local_addr().unwrap())
            .add_root_certificate(root)
            .build()
            .unwrap(),
    };
    let url = format!("https://{APP}/sdk/appservice/resource-share/callback")
        .parse::<url::Url>()
        .unwrap();
    let body = json!({"operation":"resume"});
    let post = || clients.post(url.clone(), &body);
    let serve = serve_one_connection(
        gateway,
        tls.clone(),
        &[
            ("200 OK", r#"{"ok":true}"#),
            ("200 OK", r#"{"ok":false}"#),
            (
                "307 Temporary Redirect\r\nLocation: /elsewhere",
                r#"{"ok":false}"#,
            ),
            ("503 Unavailable", "{}"),
        ],
    );
    let check = async {
        assert_eq!(post().await.unwrap()["ok"], true);
        assert_eq!(post().await.unwrap()["ok"], false);
        assert_eq!(post().await.unwrap()["ok"], false);
        assert!(post().await.is_err());
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(serve, check);
        let ((), result) = tokio::join!(
            serve_one_connection(standard, tls, &[("200 OK", r#"{"ok":true}"#)]),
            post(),
        );
        assert_eq!(result.unwrap()["ok"], true);
    })
    .await
    .unwrap();
}

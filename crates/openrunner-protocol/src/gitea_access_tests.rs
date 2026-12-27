//! The client of a permitted server against real endpoints, with the
//! certificate store of the system.

use openrunner_testkit::TlsMock;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn access(allow_http: bool, pem: Option<&str>) -> Access {
    Access {
        allow_http,
        roots: pem.map(|pem| Roots::parse(pem.as_bytes()).unwrap()),
    }
}

fn client(access: &Access) -> Client {
    let common = http::client(&Proxies::default(), &Settings::default()).unwrap();
    Connector::default().client(&common, access).unwrap()
}

async fn is_reached(client: &Client, url: &str) -> bool {
    client.get(url).send().await.is_ok()
}

async fn answers(server: &MockServer) {
    let ok = ResponseTemplate::new(200);
    Mock::given(any()).respond_with(ok).mount(server).await;
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_permission_opens_a_server_without_encryption() {
    let server = MockServer::start().await;
    answers(&server).await;
    assert!(!is_reached(&client(&Access::default()), &server.uri()).await);
    assert!(is_reached(&client(&access(true, None)), &server.uri()).await);
    let tls = TlsMock::start().await;
    let other = client(&access(false, Some(tls.root_pem())));
    assert!(!is_reached(&other, &server.uri()).await);
}

#[tokio::test(flavor = "current_thread")]
async fn only_the_given_authority_opens_a_server_with_an_unknown_one() {
    let (tls, other) = (TlsMock::start().await, TlsMock::start().await);
    answers(tls.server()).await;
    let url = tls.url("/");
    assert!(!is_reached(&client(&Access::default()), &url).await);
    assert!(!is_reached(&client(&access(true, None)), &url).await);
    assert!(!is_reached(&client(&access(false, Some(other.root_pem()))), &url).await);
    assert!(is_reached(&client(&access(false, Some(tls.root_pem()))), &url).await);
}

#[tokio::test(flavor = "current_thread")]
async fn certificates_are_kept_without_what_is_beside_them() {
    let (one, two) = (TlsMock::start().await, TlsMock::start().await);
    let key = "-----BEGIN PRIVATE KEY-----\ncGxhbnRlZC1zZWNyZXQ=\n-----END PRIVATE KEY-----\n";
    let text = format!("# note\n{}{key}{}", one.root_pem(), two.root_pem());
    let roots = Roots::parse(text.as_bytes()).unwrap();
    assert_eq!(roots.0.len(), 2);
    let pem = roots.to_pem();
    assert_eq!(pem.matches("BEGIN").count(), 2);
    assert!(!pem.contains("PRIVATE") && pem.lines().all(|line| line.len() <= PEM_LINE));
    assert_eq!(Roots::parse(pem.as_bytes()).unwrap(), roots);
}

#[test]
fn a_file_without_a_certificate_is_refused() {
    for (text, error) in [
        ("", RootsError::Empty),
        ("no certificate", RootsError::Empty),
        ("-----BEGIN CERTIFICATE-----\nAAAA\n", RootsError::Pem),
        (
            "-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n",
            RootsError::Pem,
        ),
    ] {
        assert_eq!(Roots::parse(text.as_bytes()), Err(error), "{text}");
    }
    let text = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    let common = http::client(&Proxies::default(), &Settings::default()).unwrap();
    let built = Connector::default().client(&common, &access(false, Some(text)));
    assert!(built.is_err(), "it is no certificate");
}

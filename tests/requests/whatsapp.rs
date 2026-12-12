use serial_test::serial;

use crate::support::{EnvGuard, SignedIn, app, submit};

const ALICE: &str = "10000000001@s.whatsapp.net";
const ALICE_URL: &str = "/whatsapp?chat=10000000001%40s.whatsapp.net";

#[tokio::test]
#[serial]
async fn whatsapp_is_disabled_and_says_it_is_not_linked() {
    app(|request, _ctx| async move {
        let page = request.get("/whatsapp").signed_in().await;
        assert_eq!(page.status_code(), 200);
        let html = page.text();
        assert!(html.contains("Non lié — bibliothèque à choisir par le propriétaire"), "{html}");
        assert!(!html.contains("QR") || html.contains("aucun QR"), "no QR offered");
        let html = submit(&request, "/whatsapp/messages", "/whatsapp", &[("chat", ALICE), ("text", "Bonjour")]).await;
        assert!(html.contains("WhatsApp n’est pas lié sur cette instance : rien n’est parti."), "{html}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn whatsapp_with_the_fake_client_drafts_then_sends_only_on_click() {
    let _client = EnvGuard::set("WHATSAPP_CLIENT", "fake");
    let _engine = (EnvGuard::set("ASK_ENGINE", "fake"), EnvGuard::set("ASK_FAKE_TEXT", "Avec plaisir, à demain !"));
    app(|request, _ctx| async move {
        let html = request.get("/whatsapp").signed_in().await.text();
        assert!(html.contains("Connecté (client factice)"), "{html}");
        assert!(html.contains("Alice Exemple"));
        let html = request.get(ALICE_URL).signed_in().await.text();
        assert!(html.contains("Salut ! On se voit demain ?"));
        assert!(!html.contains("class=\"wa-msg out\""), "nothing sent by itself");

        let html = submit(&request, "/whatsapp/drafts/suggestions", ALICE_URL, &[("chat", ALICE)]).await;
        assert!(html.contains("Brouillon proposé : relis-le avant d’envoyer."), "{html}");
        assert!(html.contains(">Avec plaisir, à demain !</textarea>"), "{html}");
        assert!(!html.contains("class=\"wa-msg out\""), "a suggestion is never sent");

        let html =
            submit(&request, "/whatsapp/drafts", ALICE_URL, &[("chat", ALICE), ("text", "Avec plaisir !")]).await;
        assert!(html.contains(">Avec plaisir !</textarea>"), "{html}");

        let html =
            submit(&request, "/whatsapp/messages", ALICE_URL, &[("chat", ALICE), ("text", "Avec plaisir !")]).await;
        assert!(html.contains("Message envoyé."), "{html}");
        assert!(html.contains("<li class=\"wa-msg out\"><span class=\"wa-txt\">Avec plaisir !</span></li>"), "{html}");
        assert!(html.contains("></textarea>"), "draft cleared");
    })
    .await;
}

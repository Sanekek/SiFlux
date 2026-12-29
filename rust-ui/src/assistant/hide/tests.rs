use super::*;
use serde_json::json;

fn covered(text: &str) -> String {
    Hidden::default().cover(vec![], false).text("your message", text)
}

#[test]
fn harmless_text_stays_as_it_is() {
    for text in [
        "token = 5",
        "int token = 5; password = readPassword();",
        "String token = nextToken(\"a,b\");",
        "const char* password = \"\";",
        "const char* password = \"your_password\";",
        "#define WIFI_PASS \"YOUR-WIFI-PASSWORD-HERE\"",
        "password = \"xxxxxxxxxxxx\"; pass = \"<password>\";",
        "Serial.println(\"Password: \"); Serial.println(\"temperature 25 C\");",
        "String secretMessage = \"Meet me at 10 o'clock\"; token = \"temperature\";",
        "const char* tokenUrl = \"https://example.com/oauth2/token\";",
        "passwordPrompt = \"Type 8 characters or more\";",
        "Look in /home/ada/Arduino/blink, ~/x or C:/Users/ada and /dev/ttyUSB0.",
        "Use task-or-event-driven-code-without-delays-123456, sk-ant-… or AIza keys?",
        "sk-ant-api03-xxxxxxxxxxxxxxxxxxxxxxxx",
        "A file starts with -----BEGIN PRIVATE KEY----- if it has a private key.",
        "WiFi.begin(ssid, password); lcd.begin(\"abcdefgh1\", \"abcdefgh2\");",
        "Don't store the user's password. It's bad.",
        "Bearer tokens are long.",
        "#define PASS \"REPLACE_WITH_YOUR_PASSWORD\"\n#define PASS2 \"PUT_YOUR_PASSWORD_HERE\"",
        "password = \"your password goes here\";",
        "pass(\"Test 1 passed\"); lowPass = \"cutoff 100 Hz\"; wrongPassword(\"Access denied 1\");",
        "if (l == \"-----BEGIN PRIVATE KEY-----\") { readTheWholeKeyFromTheFile(l); } if (l == \"-----END PRIVATE KEY-----\") {}",
        "\"{\\\"password\\\":\\\"\" + pass + \"\\\",\\\"id\\\":1234567890}\"",
        "// password\nString page = \"index-1234.html\";",
    ] {
        assert_eq!(covered(text), text);
    }
}

#[test]
fn realistic_secrets_are_hidden_and_nothing_else() {
    let block = "-----BEGIN RSA PRIVATE KEY-----\\n\" \\\n\"MIIEpAIBAAKCAQEA1c7YqJ1N4nXy0m3Qk8d2Zt5Vv9PzKq6HhLwR\\n\" \\\n\
            \"Zt5Vv9PzKq6HhLwR4eBxTg==\\n\" \\\n\"-----END RSA PRIVATE KEY-----";
    for (text, shown) in [
        ("const char* password = \"sunny-Day42\";", "const char* password = \"***1***\";"),
        ("const char password[] PROGMEM = \"sunny-Day42\";", "const char password[] PROGMEM = \"***1***\";"),
        ("char pass[32] = {\"sunny-Day42\"};", "char pass[32] = {\"***1***\"};"),
        ("password = PSTR(\"sunny-Day42\");", "password = PSTR(\"***1***\");"),
        ("password = String(F(\"sunny-Day42\"));", "password = String(F(\"***1***\"));"),
        ("password = R\"(sunny-Day42)\"; x = \"a\";", "password = R\"(***1***)\"; x = \"a\";"),
        ("password = /* home */ \"sunny-Day42\";", "password = /* home */ \"***1***\";"),
        ("password = // home\n  \"sunny-Day42\";", "password = // home\n  \"***1***\";"),
        ("// password: \"sunny-Day42\"", "// password: \"***1***\""),
        ("\"{\\\"password\\\":\\\"sunny-Day42\\\"}\"", "\"{\\\"password\\\":\\\"***1***\\\"}\""),
        ("j = R\"x({\"password\":\"sunny-Day42\"})x\";", "j = R\"x({\"password\":\"***1***\"})x\";"),
        ("strlcpy(wifi_pass, \"sunny-Day42\", 32);", "strlcpy(wifi_pass, \"***1***\", 32);"),
        ("prefs.putString(\"password\", \"sunny-Day42\");", "prefs.putString(\"password\", \"***1***\");"),
        ("WiFi.begin(\"Home;2\", \"sunny-Day42\");", "WiFi.begin(\"Home;2\", \"***1***\");"),
        ("#define WIFI_PASS \"correct horse battery\"", "#define WIFI_PASS \"***1***\""),
        ("{\"password\": \"sunny-Day42\"}", "{\"password\": \"***1***\"}"),
        ("doc[\"token\"] = \"9f8e7d6c5b4a\";", "doc[\"token\"] = \"***1***\";"),
        ("password =\n  'schöner Tag 1'", "password =\n  '***1***'"),
        ("if (wifiPass == String(\"sunny-Day42\"))", "if (wifiPass == String(\"***1***\"))"),
        ("WiFi.begin(\"Home, 2nd floor\", \"sunny-Day42\");", "WiFi.begin(\"Home, 2nd floor\", \"***1***\");"),
        ("Is sk-ant-api03-Ab3-dE_fGh1jKlMn0pQ ok?", "Is ***1*** ok?"),
        ("sk-or-v1-0123456789abcdef0123456789abcdef", "***1***"),
        ("(AIzaSyA1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6)", "(***1***)"),
        ("Authorization: Bearer eyJhbGciOi.JIUzI1NiIs/InR5", "Authorization: Bearer ***1***"),
        (block, "-----BEGIN RSA PRIVATE KEY-----***1***-----END RSA PRIVATE KEY-----"),
    ] {
        assert_eq!(covered(text), shown);
    }
    let cut = "-----BEGIN PRIVATE KEY-----\nMIIEpAIBAAKCAQEA1c7YqJ1N4nXy0m3Qk8d2Zt5Vv9PzKq6HhLwR\nWhat is this?";
    assert_eq!(covered(cut), "-----BEGIN PRIVATE KEY-----***1***What is this?");
    // A cut key does not take the text up to the end of the next one.
    let both = covered(&format!("{cut}\n{cut}\n-----END PRIVATE KEY-----"));
    assert!(both.starts_with("-----BEGIN PRIVATE KEY-----***1***What is this?\n-----BEGIN"), "{both}");
    assert!(!both.contains("MIIE"), "{both}");
}

#[test]
fn a_value_has_one_number_everywhere() {
    let mut hidden = Hidden::default();
    let mut data = json!({"project":{"files":{
        "a.ino":"join(\"sunny-Day42\"); // sunny-Day42x\n","b.h":"#define PASS \"sunny-Day42\"\r\n",
        "c.h":"String password = \"mountain\"; int mountain = 1;"},"graph":null}});
    let mut cover = hidden.cover(vec!["any-key-of-ours"], false);
    cover.project(&mut data);
    assert_eq!(data["project"]["files"]["a.ino"], "join(\"***1***\"); // sunny-Day42x\n");
    assert_eq!(data["project"]["files"]["b.h"], "#define PASS \"***1***\"\r\n");
    assert_eq!(data["project"]["files"]["c.h"], "String password = \"***2***\"; int mountain = 1;");
    assert_eq!(cover.text("your message", "Is sunny-Day42 good?"), "Is ***1*** good?");
    assert_eq!(cover.note().unwrap(), "Hid 2 passwords in a.ino, b.h and 2 more");
    assert_eq!(cover.text("your message", "<any-key-of-ours>"), "<***3***>");
    assert_eq!(cover.note().unwrap(), "Hid 3 secrets in a.ino, b.h and 2 more");
    // Later requests keep the numbers.
    let mut cover = hidden.cover(vec![], false);
    assert_eq!(cover.text("x.h", "PASS \"mountain\""), "PASS \"***2***\"");
    assert_eq!(cover.note().unwrap(), "Hid 1 password in x.h");
    assert_eq!(hidden.cover(vec![], false).note(), None);
}

#[test]
fn replies_get_the_values_back() {
    let mut hidden = Hidden::default();
    // The user's own stars are no hidden value.
    let old = "// ***1***\nString password = \"sunny\\\"-Day42\";\n";
    let sent = hidden.cover(vec![], false).text("a.ino", old);
    assert_eq!(sent, "// ***1***\nString password = \"***2***\";\n");
    let files = BTreeMap::from([("a.ino".to_owned(), old.to_owned())]);
    let reply = |text: &str| {
        json!({"summary":"Kept ***2***.","files":[{"name":"a.ino","text":text}],
            "commands":[{"command":"x ***2***","purpose":"y"}]})
        .to_string()
    };
    let back: Value = serde_json::from_str(&hidden.restore(&reply(&sent), &files).unwrap()).unwrap();
    assert_eq!(back["files"][0]["text"], old);
    assert_eq!(
        (&back["summary"], &back["commands"][0]["command"]),
        (&json!("Kept ********."), &json!("x ********"))
    );
    // Stars must not replace a password. Taking it out is fine.
    for stars in ["***", "********", "***7***"] {
        let error = hidden.restore(&reply(&sent.replace("***2***", stars)), &files).unwrap_err().to_string();
        assert!(error.contains("a.ino") && error.contains("Nothing applied"), "{error}");
    }
    let without = hidden.restore(&reply("// ***1***\n/****/\n"), &files).unwrap();
    assert!(without.contains("// ***1***\\n/****/"), "{without}");
    // Also inside of longer texts, for one of two, or in another file.
    let two = "a = \"Bearer sunny1-Day42abcdefgh\";\nPASS \"sunny-Day42\"\nPASS2 \"sunny-Day42\"\n";
    let sent = hidden.cover(vec![], false).text("a.ino", two);
    let files = BTreeMap::from([("a.ino".to_owned(), two.to_owned()), ("b.h".into(), String::new())]);
    assert!(hidden.restore(&reply(&sent), &files).is_ok());
    for wrong in [sent.replacen("***3***", "***", 1), sent.replacen("***4***", "********", 1)] {
        assert_ne!(wrong, sent);
        assert!(hidden.restore(&reply(&wrong), &files).is_err(), "{wrong}");
    }
    let moved = json!({"files":[{"name":"a.ino","text":""},{"name":"b.h","text":"PASS \"********\""}]});
    assert!(hidden.restore(&moved.to_string(), &files).unwrap_err().to_string().contains("b.h"));
    let moved = json!({"files":[{"name":"a.ino","text":""},{"name":"b.h","text":"PASS \"***4***\""}]});
    assert!(hidden.restore(&moved.to_string(), &files).unwrap().contains("sunny-Day42"));
    // Values only go into files.
    let wired = json!({"connect":[{"a":"***4***","b":"uno.D2"}]}).to_string();
    assert!(!hidden.restore(&wired, &files).unwrap_err().to_string().contains("sunny"));
    // Turned off, the user's own stars still get no value of before.
    let own = "// ***4*** and ***99***";
    let sent = hidden.cover(vec![], true).text("a.ino", own);
    let files = BTreeMap::from([("a.ino".to_owned(), own.to_owned())]);
    assert!(hidden.restore(&reply(&sent), &files).unwrap().contains(own));
    for untouched in ["not json ***1***", "{\"files\":[]}"] {
        assert_eq!(hidden.restore(untouched, &files).unwrap(), untouched);
    }
}

#[test]
fn targeted_edits_restore_secrets_and_reject_destroyed_stars() {
    let mut hidden = Hidden::default();
    let old = "String password = \"sunny-Day42\";\nvoid setup() { delay(100); }\n";
    let sent = hidden.cover(vec![], false).text("a.ino", old);
    assert_eq!(sent, "String password = \"***1***\";\nvoid setup() { delay(100); }\n");
    let files = BTreeMap::from([("a.ino".to_owned(), old.to_owned())]);

    // Editing around the secret preserves it and restores both old and new.
    let edit_reply = json!({
        "summary": "Kept ***1*** and sped up blink.",
        "files": [],
        "edits": [{"name": "a.ino", "old": "String password = \"***1***\";\nvoid setup() { delay(100); }", "new": "String password = \"***1***\";\nvoid setup() { delay(50); }"}]
    });
    let restored: Value = serde_json::from_str(&hidden.restore(&edit_reply.to_string(), &files).unwrap()).unwrap();
    assert_eq!(restored["summary"], "Kept ******** and sped up blink.");
    assert_eq!(restored["edits"][0]["old"], "String password = \"sunny-Day42\";\nvoid setup() { delay(100); }");
    assert_eq!(restored["edits"][0]["new"], "String password = \"sunny-Day42\";\nvoid setup() { delay(50); }");

    // Replacing the secret with plain stars or bogus numbered stars is refused.
    for bad in ["***", "********", "***9***"] {
        let reply = json!({
            "summary": "Update",
            "files": [],
            "edits": [{"name": "a.ino", "old": "password = \"***1***\";", "new": format!("password = \"{bad}\";")}]
        });
        let error = hidden.restore(&reply.to_string(), &files).unwrap_err().to_string();
        assert!(error.contains("a.ino") && error.contains("Nothing applied"), "{bad}: {error}");
    }

    // Moving a secret from an existing file (via edits) to a new file (via files) succeeds.
    let moved = json!({
        "summary": "Split secrets",
        "files": [{"name": "secrets.h", "text": "#define WIFI_PASS \"***1***\"\n"}],
        "edits": [{"name": "a.ino", "old": "String password = \"***1***\";", "new": "#include \"secrets.h\"\nString password = WIFI_PASS;"}]
    });
    let restored: Value = serde_json::from_str(&hidden.restore(&moved.to_string(), &files).unwrap()).unwrap();
    assert_eq!(restored["files"][0]["text"], "#define WIFI_PASS \"sunny-Day42\"\n");
    assert_eq!(restored["edits"][0]["old"], "String password = \"sunny-Day42\";");

    // Using a hidden value in a filename is refused.
    let bad_name = json!({
        "summary": "Bad name",
        "files": [{"name": "***1***.h", "text": "// ok"}],
        "edits": []
    });
    assert!(hidden.restore(&bad_name.to_string(), &files).is_err());
}

/// As large as a prompt can be, and as hard to read.
#[test]
fn large_text_takes_no_time() {
    for part in [
        "{\"abcdefgh1\", 'x'},\n",
        "{\\\"id\\\":12,",
        "sk-",
        "R\"(",
        "\"",
        "\\\"",
        "'",
        "/*",
        "***1",
        "-----BEGIN PRIVATE KEY-----\n",
        "password = \"",
        "WiFi.begin(\"",
        "[",
    ] {
        let text = format!("pass = \"sunny-Day42\";\n{}", part.repeat(1_000_000 / part.len()));
        let began = std::time::Instant::now();
        assert!(covered(&text).starts_with("pass = \"***1***\""));
        assert!(began.elapsed() < std::time::Duration::from_secs(4), "{part}: {:?}", began.elapsed());
    }
}

#[test]
fn odd_text_never_fails() {
    for text in [
        "\"",
        "'",
        "\"\\",
        "password=\"\\",
        "***",
        "***1",
        "***99999999999999999999***",
        "ä\"ü",
        "[\"]=\"abcdefgh1\"",
    ] {
        covered(text);
        let mut hidden = Hidden::default();
        hidden.cover(vec![], false).learn("pass = \"sunny-Day42\"");
        hidden.replace(text, |value| value);
    }
}

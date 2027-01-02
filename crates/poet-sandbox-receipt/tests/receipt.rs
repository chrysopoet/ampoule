//! Signed receipts: what verifies, what does not, and the key.

use std::path::PathBuf;

use poet_sandbox_secrets::{SecretError, SecretStore, UnsupportedStore};
use poet_sandbox_testkit::FakeSecretStore;

use poet_sandbox::{
    Access, Changeset, ChecksRecord, CommandRecord, Decision, GrantRecord, GuestExit, Host,
    IgnoredCount, Receipt, SecretBinding, SeedRecord, ToolchainRecord,
};
use poet_sandbox_receipt::Error;
use poet_sandbox_receipt::{
    receipt_json, signed_bytes, verify, ReceiptKey, ALGORITHM, PUBLIC_KEY_BYTES, SIGNATURE_BYTES,
};
use serde_json::{json, Value as Json};

fn receipt() -> Receipt {
    Receipt {
        image_digest: "a".repeat(64),
        grants: vec![
            GrantRecord {
                host: PathBuf::from("/copies/1/root"),
                guest: "/work".into(),
                access: Access::ReadWrite,
            },
            GrantRecord {
                host: PathBuf::from("/home/me/vendor"),
                guest: "/vendor".into(),
                access: Access::ReadOnly,
            },
        ],
        hosts: vec![poet_sandbox::HostRule::Name(
            Host::new("crates.io").unwrap(),
        )],
        bindings: vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![Host::new("crates.io").unwrap()],
        }],
        decisions: vec![Decision {
            host: "crates.io".into(),
            port: 80,
            path: "/api".into(),
            allowed: true,
            allowed_by: Some("crates.io".into()),
            address: Some("93.184.216.34".parse().unwrap()),
            substitutions: 1,
        }],
        changeset: Changeset {
            added: vec![poet_sandbox::Change::file("new.txt")],
            changed: vec![],
            deleted: vec![],
        },
        checks: ChecksRecord {
            build: "poet-sandbox-engine 0.1.0".into(),
            interfaces: vec![],
            mounts: vec![("/work".into(), false)],
        },
        ports: vec![11434],
        toolchains: vec![ToolchainRecord {
            tool: "go".into(),
            version: "1.27.4".into(),
            digest: "b".repeat(64),
            image_digest: "c".repeat(64),
        }],
        ignored: IgnoredCount {
            added: 2305,
            changed: 0,
            deleted: 1,
        },
        commands: vec![
            CommandRecord {
                argv: vec!["make".into(), "test".into()],
                exit: GuestExit::Code(0),
            },
            CommandRecord {
                argv: vec!["sleep".into(), "9".into()],
                exit: GuestExit::TimedOut,
            },
        ],
        applied: vec![],
        discarded: vec![],
        clone_of: None,
        seeds: vec![SeedRecord {
            path: "target".into(),
            digest: "c".repeat(64),
        }],
        sockets: vec![],
        policy: Some("workspace".into()),
    }
}

fn signed(key: &ReceiptKey) -> Json {
    signed_receipt(&receipt(), key)
}

fn signed_receipt(receipt: &Receipt, key: &ReceiptKey) -> Json {
    let receipt = receipt_json(receipt, key).unwrap();
    json!({"receipt": receipt, "signature": key.sign(&receipt).unwrap()})
}

/// A network decision for `host`, allowed or not.
fn decision(host: &str, allowed: bool) -> Decision {
    Decision {
        host: host.into(),
        port: 443,
        path: String::new(),
        allowed,
        allowed_by: allowed.then(|| host.to_string()),
        address: None,
        substitutions: 0,
    }
}

/// The receipt with three decisions in its boundary log.
fn three_decisions() -> Receipt {
    Receipt {
        decisions: vec![
            decision("crates.io", true),
            decision("static.crates.io", true),
            decision("elsewhere.example", false),
        ],
        ..receipt()
    }
}

/// The key made from fixed seeds, so its public key and the log's links are the same on every run.
fn fixed_key() -> ReceiptKey {
    let store = FakeSecretStore::default();
    store.write(ACCOUNT, "07".repeat(64).as_bytes()).unwrap();
    ReceiptKey::load(&store, ACCOUNT).unwrap().unwrap()
}

/// The account the tests keep the key under.
const ACCOUNT: &str = "0123456789abcdef0123456789abcdef/receipt-key";

fn new_key() -> (FakeSecretStore, ReceiptKey) {
    let store = FakeSecretStore::default();
    let key = ReceiptKey::load_or_create(&store, ACCOUNT).unwrap();
    (store, key)
}

#[test]
fn a_warmed_key_signs_a_receipt_that_verifies_and_has_the_same_public_key() {
    let key = fixed_key();
    let before = key.public_key();
    key.warm();
    key.warm();
    assert_eq!(key.public_key(), before);
    let document = signed(&key);
    assert_eq!(verify(&document).unwrap().public_key, before);
}

/// The signed bytes of a receipt are pinned, its boundary log's seal aside: a signature of the
/// randomised kind differs on each run. The log's link is the SHA-512 of 64 zero bytes and the
/// decision's canonical bytes.
#[test]
fn the_signed_bytes_of_a_receipt_are_pinned() {
    let key = fixed_key();
    let mut receipt = receipt_json(&receipt(), &key).unwrap();
    assert_eq!(
        receipt["decisions"]["seal"]["public_key"].as_str(),
        Some(key.public_key().as_str())
    );
    receipt["decisions"]["seal"] = json!("SEAL");
    // The SHA-512 of 64 zero bytes and the decision's canonical bytes, made with `shasum -a 512`.
    const LINK: &str = "f6a42c0c2a55047e2bf5064b02faca8eb77de95360c4b1ee2da8067c451276589672059efd7f10b367b7600521efbfcc5a9f065e29c91824fe5ebb28e6dd75ff";
    let bytes = signed_bytes(&receipt).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(
        text,
        format!(
            "poet-sandbox-receipt-1\n{{\"applied\":[],\"bindings\":[{{\"hosts\":[\"crates.io\"],\"name\":\"TOKEN\"}}],\"changeset\":{{\"added\":[{{\"kind\":\"file\",\"path\":\"new.txt\"}}],\"changed\":[],\"deleted\":[]}},\"checks\":{{\"build\":\"poet-sandbox-engine 0.1.0\",\"interfaces\":[],\"mounts\":[{{\"path\":\"/work\",\"read_only\":false}}]}},\"clone_of\":null,\"commands\":[{{\"argv\":[\"make\",\"test\"],\"exit\":{{\"code\":0}}}},{{\"argv\":[\"sleep\",\"9\"],\"exit\":{{\"timed_out\":true}}}}],\"decisions\":{{\"count\":1,\"events\":[{{\"event\":{{\"address\":\"93.184.216.34\",\"allowed\":true,\"allowed_by\":\"crates.io\",\"host\":\"crates.io\",\"path\":\"/api\",\"port\":80,\"substitutions\":1}},\"link\":\"{LINK}\"}}],\"form\":\"poet-seal-chain-1\",\"head\":\"{LINK}\",\"seal\":\"SEAL\"}},\"discarded\":[],\"grants\":[{{\"access\":\"rw\",\"guest\":\"/work\",\"host\":\"/copies/1/root\"}},{{\"access\":\"ro\",\"guest\":\"/vendor\",\"host\":\"/home/me/vendor\"}}],\"hosts\":[\"crates.io\"],\"ignored\":{{\"added\":2305,\"changed\":0,\"deleted\":1}},\"image_digest\":\"{}\",\"policy\":\"workspace\",\"ports\":[11434],\"seeds\":[{{\"digest\":\"{SEED}\",\"path\":\"target\"}}],\"sockets\":[],\"toolchains\":[{{\"digest\":\"{}\",\"image_digest\":\"{}\",\"tool\":\"go\",\"version\":\"1.27.4\"}}]}}",
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64),
            LINK = LINK,
            SEED = "c".repeat(64),
        )
    );
}

#[test]
fn a_signed_receipt_verifies_with_the_key_that_signed_it() {
    let (_store, key) = new_key();
    let verified = verify(&signed(&key)).unwrap();
    assert_eq!(verified.public_key, key.public_key());
}

#[test]
fn a_changed_receipt_or_signature_does_not_verify() {
    let (_store, key) = new_key();
    let mut changed = signed(&key);
    changed["receipt"]["changeset"]["added"][0]["path"] = json!("other.txt");
    assert_eq!(verify(&changed).unwrap_err().code(), "receipt_invalid");

    let mut forged = signed(&key);
    let value = forged["signature"]["value"].as_str().unwrap().to_string();
    let flipped = if value.starts_with('0') { "1" } else { "0" };
    forged["signature"]["value"] = json!(format!("{flipped}{}", &value[1..]));
    assert_eq!(verify(&forged).unwrap_err().code(), "receipt_invalid");

    let (_other_store, other) = new_key();
    let mut swapped = signed(&key);
    swapped["signature"]["public_key"] = json!(other.public_key());
    assert_eq!(verify(&swapped).unwrap_err().code(), "receipt_invalid");

    let mut unsigned = signed(&key);
    unsigned.as_object_mut().unwrap().remove("signature");
    assert_eq!(verify(&unsigned).unwrap_err().code(), "receipt_invalid");

    let mut other_algorithm = signed(&key);
    other_algorithm["signature"]["algorithm"] = json!("rsa");
    assert_eq!(
        verify(&other_algorithm).unwrap_err().code(),
        "receipt_invalid"
    );
}

#[test]
fn a_signature_is_ed25519_and_ml_dsa_65_together_with_exact_lengths() {
    let (_store, key) = new_key();
    let signature = &signed(&key)["signature"];
    assert_eq!(signature["algorithm"], "id-MLDSA65-Ed25519-SHA512");
    assert_eq!(ALGORITHM, "id-MLDSA65-Ed25519-SHA512");
    // ML-DSA-65 precedes Ed25519 in both fields.
    assert_eq!(PUBLIC_KEY_BYTES, 32 + 1952);
    assert_eq!(SIGNATURE_BYTES, 64 + 3309);
    assert_eq!(
        signature["public_key"].as_str().unwrap().len(),
        2 * PUBLIC_KEY_BYTES
    );
    assert_eq!(
        signature["value"].as_str().unwrap().len(),
        2 * SIGNATURE_BYTES
    );
}

#[test]
fn both_parts_must_verify_so_one_changed_or_stripped_does_not() {
    let (_store, key) = new_key();
    let (_other_store, other) = new_key();
    let document = signed(&key);
    let value = document["signature"]["value"].as_str().unwrap().to_string();
    let public = document["signature"]["public_key"]
        .as_str()
        .unwrap()
        .to_string();
    let theirs = other.public_key();
    // The hex of the ML-DSA-65 part ends here, in the value and in the key.
    let (ml_value, ml_key) = (2 * 3309, 2 * 1952);
    let flip = |text: &str, at: usize| {
        let mut bytes = text.as_bytes().to_vec();
        bytes[at] = if bytes[at] == b'0' { b'1' } else { b'0' };
        String::from_utf8(bytes).unwrap()
    };
    let cases = [
        ("the ML-DSA-65 signature changed", "value", flip(&value, 0)),
        (
            "the Ed25519 signature changed",
            "value",
            flip(&value, ml_value),
        ),
        (
            "the ML-DSA-65 signature stripped",
            "value",
            value[ml_value..].to_string(),
        ),
        (
            "the Ed25519 signature stripped",
            "value",
            value[..ml_value].to_string(),
        ),
        (
            "another ML-DSA-65 key",
            "public_key",
            format!("{}{}", &theirs[..ml_key], &public[ml_key..]),
        ),
        (
            "another Ed25519 key",
            "public_key",
            format!("{}{}", &public[..ml_key], &theirs[ml_key..]),
        ),
    ];
    for (case, field, text) in cases {
        let mut changed = document.clone();
        changed["signature"][field] = json!(text);
        assert_eq!(
            verify(&changed).unwrap_err().code(),
            "receipt_invalid",
            "{case}"
        );
    }
    let mut legacy = document.clone();
    legacy["signature"]["algorithm"] = json!("ed25519+ml-dsa-65");
    assert_eq!(verify(&legacy).unwrap_err().code(), "receipt_invalid");
    let mut ed25519_only = document.clone();
    ed25519_only["signature"]["algorithm"] = json!("ed25519");
    assert_eq!(verify(&ed25519_only).unwrap_err().code(), "receipt_invalid");
}

#[test]
fn the_ed25519_part_of_the_key_is_the_seeds_key() {
    // RFC 8032, section 7.1, test 1: the seed and its public key.
    let seed = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    let public = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
    let store = FakeSecretStore::default();
    store
        .write(ACCOUNT, format!("{seed}{}", "07".repeat(32)).as_bytes())
        .unwrap();
    let key = ReceiptKey::load_or_create(&store, ACCOUNT).unwrap();
    assert!(key.public_key().ends_with(public));
    // The same seeds make the same key, so the ML-DSA-65 part is made from its seed too.
    let again = ReceiptKey::load(&store, ACCOUNT).unwrap().unwrap();
    assert_eq!(key.public_key(), again.public_key());
    assert!(verify(&signed(&key)).is_ok());
}

#[test]
fn a_kept_key_of_the_ed25519_only_form_is_refused_and_kept() {
    let store = FakeSecretStore::default();
    store.write(ACCOUNT, "ab".repeat(32).as_bytes()).unwrap();
    let error = ReceiptKey::load_or_create(&store, ACCOUNT).unwrap_err();
    assert_eq!(error.code(), "receipt_key");
    // The value is kept: a key is never replaced behind its owner's back.
    assert_eq!(
        store.read(ACCOUNT).unwrap(),
        Some("ab".repeat(32).into_bytes())
    );
}

#[test]
fn a_document_that_is_not_a_runs_is_malformed() {
    assert_eq!(
        verify(&json!({"x": 1})).unwrap_err().code(),
        "receipt_malformed"
    );
    assert_eq!(
        verify(&json!({"receipt": {}, "signature": {"algorithm": ALGORITHM}}))
            .unwrap_err()
            .code(),
        "receipt_malformed"
    );
}

#[test]
fn the_key_is_made_once_kept_and_reused() {
    let store = FakeSecretStore::default();
    assert!(ReceiptKey::load(&store, ACCOUNT).unwrap().is_none());
    let first = ReceiptKey::load_or_create(&store, ACCOUNT).unwrap();
    let again = ReceiptKey::load_or_create(&store, ACCOUNT).unwrap();
    assert_eq!(first.public_key(), again.public_key());
    assert_eq!(store.accounts(), vec![ACCOUNT.to_string()]);
    let kept = String::from_utf8(store.read(ACCOUNT).unwrap().unwrap()).unwrap();
    assert_eq!(kept.len(), 128, "two seeds of 32 bytes, in hex");
    assert!(!format!("{first:?}").contains(&kept));
}

/// A store in which another process adds its key between this one's read and its add.
struct Racing {
    inner: FakeSecretStore,
    other: String,
}

impl SecretStore for Racing {
    fn read(&self, account: &str) -> Result<Option<Vec<u8>>, SecretError> {
        self.inner.read(account)
    }
    fn add(&self, account: &str, value: &[u8]) -> Result<bool, SecretError> {
        self.inner.add(account, self.other.as_bytes())?;
        self.inner.add(account, value)
    }
    fn write(&self, account: &str, value: &[u8]) -> Result<bool, SecretError> {
        self.inner.write(account, value)
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        self.inner.delete(account)
    }
}

#[test]
fn a_key_another_process_added_meanwhile_is_the_one_used() {
    let other = FakeSecretStore::default();
    let theirs = ReceiptKey::load_or_create(&other, ACCOUNT).unwrap();
    let racing = Racing {
        inner: FakeSecretStore::default(),
        other: String::from_utf8(other.read(ACCOUNT).unwrap().unwrap()).unwrap(),
    };
    let mine = ReceiptKey::load_or_create(&racing, ACCOUNT).unwrap();
    assert_eq!(mine.public_key(), theirs.public_key());
}

#[test]
fn a_store_that_refuses_or_is_not_there_says_so_with_its_code() {
    assert_eq!(
        ReceiptKey::load_or_create(&FakeSecretStore::refusing(), ACCOUNT)
            .unwrap_err()
            .code(),
        "secret_store_failed"
    );
    assert_eq!(
        ReceiptKey::load_or_create(&UnsupportedStore, ACCOUNT)
            .unwrap_err()
            .code(),
        "secret_store_unsupported"
    );
}

/// The receipt's content stays: each network decision is an event of the boundary log, in order,
/// with the same fields as before, and the log is sealed with the key that signed the receipt.
#[test]
fn the_boundary_log_holds_each_decision_in_order_sealed_with_the_receipts_key() {
    let (_store, key) = new_key();
    let document = signed_receipt(&three_decisions(), &key);
    let log = &document["receipt"]["decisions"];
    assert_eq!(log["form"], "poet-seal-chain-1");
    assert_eq!(log["count"], 3);
    let hosts: Vec<&str> = log["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["event"]["host"].as_str().unwrap())
        .collect();
    assert_eq!(
        hosts,
        ["crates.io", "static.crates.io", "elsewhere.example"]
    );
    assert_eq!(log["events"][2]["event"]["allowed"], false);
    assert_eq!(log["events"][2]["event"]["allowed_by"], Json::Null);
    assert_eq!(
        log["seal"]["public_key"],
        document["signature"]["public_key"]
    );
    assert_eq!(verify(&document).unwrap().public_key, key.public_key());
}

/// A changed, removed or added decision fails the receipt's check at the index of the first
/// decision that differs, before the receipt's signature is checked.
#[test]
fn a_changed_decision_fails_the_receipts_check_at_its_index() {
    let (_store, key) = new_key();
    let document = signed_receipt(&three_decisions(), &key);
    let broken_at = |document: &Json| match verify(document) {
        Err(Error::LogBroken { index }) => index,
        other => panic!("{other:?}"),
    };

    let mut changed = document.clone();
    changed["receipt"]["decisions"]["events"][1]["event"]["allowed"] = json!(false);
    assert_eq!(broken_at(&changed), 1);
    assert_eq!(verify(&changed).unwrap_err().code(), "receipt_log_broken");

    let mut removed = document.clone();
    removed["receipt"]["decisions"]["events"]
        .as_array_mut()
        .unwrap()
        .remove(2);
    assert_eq!(broken_at(&removed), 2);

    let mut added = document.clone();
    let extra = added["receipt"]["decisions"]["events"][0].clone();
    added["receipt"]["decisions"]["events"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    assert_eq!(broken_at(&added), 3);

    // Signed again over the changed receipt, the log still fails at its index.
    let mut resigned = changed.clone();
    resigned["signature"] = key.sign(&resigned["receipt"]).unwrap();
    assert_eq!(broken_at(&resigned), 1);
}

/// A log sealed with another key than the receipt's, a log whose seal is changed, and a log that is
/// not a chain each have their own code.
#[test]
fn a_log_sealed_with_another_key_or_not_a_chain_has_its_own_code() {
    let (_store, key) = new_key();
    let (_other_store, other) = new_key();
    let theirs = receipt_json(&three_decisions(), &other).unwrap();
    let mut receipt = receipt_json(&three_decisions(), &key).unwrap();
    receipt["decisions"] = theirs["decisions"].clone();
    let document = json!({"receipt": receipt, "signature": key.sign(&receipt).unwrap()});
    assert_eq!(verify(&document).unwrap_err().code(), "receipt_log_seal");

    let mut forged = signed_receipt(&three_decisions(), &key);
    forged["receipt"]["decisions"]["count"] = json!(2);
    assert_eq!(verify(&forged).unwrap_err().code(), "receipt_log_seal");

    for part in ["seal", "head", "form"] {
        let mut stripped = signed_receipt(&three_decisions(), &key);
        stripped["receipt"]["decisions"]
            .as_object_mut()
            .unwrap()
            .remove(part);
        assert_eq!(
            verify(&stripped).unwrap_err().code(),
            "receipt_log_malformed",
            "{part}"
        );
    }
    let mut list = signed_receipt(&three_decisions(), &key);
    list["receipt"]["decisions"] = json!([]);
    assert_eq!(verify(&list).unwrap_err().code(), "receipt_log_malformed");
}

#[test]
fn every_error_of_the_receipt_has_a_listed_code() {
    let errors = [
        Error::Invalid(String::new()),
        Error::Malformed(String::new()),
        Error::Key(String::new()),
        Error::LogMalformed(String::new()),
        Error::LogSeal(String::new()),
        Error::LogBroken { index: 0 },
        Error::LogHead,
    ];
    let codes: Vec<&str> = errors.iter().map(Error::code).collect();
    assert_eq!(codes, Error::CODES);
}

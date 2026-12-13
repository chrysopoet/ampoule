//! Signed receipts (ADR 8d5k): what verifies, what does not, and the key.

use std::path::PathBuf;

use ampoule_secrets::{SecretError, SecretStore, UnsupportedStore};
use ampoule_testkit::FakeSecretStore;

use ampoule_receipt::{
    receipt_json, signed_bytes, verify, ReceiptKey, ALGORITHM, PUBLIC_KEY_BYTES, SIGNATURE_BYTES,
};
use ampoule_sandbox::{
    Access, Changeset, ChecksRecord, CommandRecord, Decision, GrantRecord, GrantTransport,
    GuestExit, Host, IgnoredCount, Receipt, SecretBinding, ToolchainRecord,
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
                transport: GrantTransport::Share,
                image_digest: None,
                skipped: 0,
            },
            GrantRecord {
                host: PathBuf::from("/home/me/vendor"),
                guest: "/vendor".into(),
                access: Access::ReadOnly,
                transport: GrantTransport::Disk,
                image_digest: Some("d".repeat(64)),
                skipped: 2,
            },
        ],
        hosts: vec![ampoule_sandbox::HostRule::Name(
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
            added: vec![ampoule_sandbox::Change::file("new.txt")],
            changed: vec![],
            deleted: vec![],
        },
        checks: ChecksRecord {
            build: "ampoule-agent 0.1.0".into(),
            interfaces: vec![],
            mounts: vec![("/work".into(), false)],
        },
        ports: vec![11434],
        toolchains: vec![ToolchainRecord {
            tool: "go".into(),
            version: "1.27.4".into(),
            digest: "b".repeat(64),
            image_digest: "c".repeat(64),
            resolved: true,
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
        sockets: vec![],
        policy: Some("workspace".into()),
    }
}

fn signed(key: &ReceiptKey) -> Json {
    let receipt = receipt_json(&receipt());
    json!({"receipt": receipt, "signature": key.sign(&receipt).unwrap()})
}

/// The account the tests keep the key under.
const ACCOUNT: &str = "0123456789abcdef0123456789abcdef/receipt-key";

fn new_key() -> (FakeSecretStore, ReceiptKey) {
    let store = FakeSecretStore::default();
    let key = ReceiptKey::load_or_create(&store, ACCOUNT).unwrap();
    (store, key)
}

#[test]
fn the_signed_bytes_of_a_receipt_are_pinned() {
    let bytes = signed_bytes(&receipt_json(&receipt())).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(
        text,
        format!(
            "ampoule-receipt-16\n{{\"applied\":[],\"bindings\":[{{\"hosts\":[\"crates.io\"],\"name\":\"TOKEN\"}}],\"changeset\":{{\"added\":[{{\"kind\":\"file\",\"path\":\"new.txt\"}}],\"changed\":[],\"deleted\":[]}},\"checks\":{{\"build\":\"ampoule-agent 0.1.0\",\"interfaces\":[],\"mounts\":[{{\"path\":\"/work\",\"read_only\":false}}]}},\"commands\":[{{\"argv\":[\"make\",\"test\"],\"exit\":{{\"code\":0}}}},{{\"argv\":[\"sleep\",\"9\"],\"exit\":{{\"timed_out\":true}}}}],\"decisions\":[{{\"address\":\"93.184.216.34\",\"allowed\":true,\"allowed_by\":\"crates.io\",\"host\":\"crates.io\",\"path\":\"/api\",\"port\":80,\"substitutions\":1}}],\"discarded\":[],\"grants\":[{{\"access\":\"rw\",\"guest\":\"/work\",\"host\":\"/copies/1/root\",\"transport\":\"share\"}},{{\"access\":\"ro\",\"guest\":\"/vendor\",\"host\":\"/home/me/vendor\",\"image_digest\":\"{}\",\"skipped\":2,\"transport\":\"disk\"}}],\"hosts\":[\"crates.io\"],\"ignored\":{{\"added\":2305,\"changed\":0,\"deleted\":1}},\"image_digest\":\"{}\",\"policy\":\"workspace\",\"ports\":[11434],\"sockets\":[],\"toolchains\":[{{\"digest\":\"{}\",\"image_digest\":\"{}\",\"resolved\":true,\"tool\":\"go\",\"version\":\"1.27.4\"}}]}}",
            "d".repeat(64),
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64)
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
    changed["receipt"]["decisions"][0]["allowed"] = json!(false);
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
    assert_eq!(signature["algorithm"], "ed25519+ml-dsa-65");
    assert_eq!(ALGORITHM, "ed25519+ml-dsa-65");
    // Ed25519's 32-byte key and 64-byte signature, then ML-DSA-65's 1952 and 3309 (FIPS 204).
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
    // The hex of the Ed25519 part ends here, in the value and in the key.
    let (ed_value, ed_key) = (2 * 64, 2 * 32);
    let flip = |text: &str, at: usize| {
        let mut bytes = text.as_bytes().to_vec();
        bytes[at] = if bytes[at] == b'0' { b'1' } else { b'0' };
        String::from_utf8(bytes).unwrap()
    };
    let cases = [
        (
            "the ML-DSA-65 signature changed",
            "value",
            flip(&value, value.len() - 1),
        ),
        (
            "the ML-DSA-65 signature stripped",
            "value",
            value[..ed_value].to_string(),
        ),
        (
            "the Ed25519 signature stripped",
            "value",
            value[ed_value..].to_string(),
        ),
        (
            "another ML-DSA-65 key",
            "public_key",
            format!("{}{}", &public[..ed_key], &theirs[ed_key..]),
        ),
        (
            "another Ed25519 key",
            "public_key",
            format!("{}{}", &theirs[..ed_key], &public[ed_key..]),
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
    assert!(key.public_key().starts_with(public));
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

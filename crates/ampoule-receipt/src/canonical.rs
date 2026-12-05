//! The canonical bytes of a JSON value (ADR 0019): no spaces, the keys of every object in byte order,
//! strings escaped as JSON escapes them. Written here, so they do not depend on the order of
//! `serde_json`'s maps, which a feature of another crate can change.

use serde_json::Value as Json;

/// The canonical bytes of `value`. Fails, with the reason, on a number that is not an integer: a
/// receipt has none, and their text has more than one form.
pub fn canonical(value: &Json) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    write(value, &mut out)?;
    Ok(out)
}

fn write(value: &Json, out: &mut Vec<u8>) -> Result<(), String> {
    match value {
        Json::Null => out.extend_from_slice(b"null"),
        Json::Bool(true) => out.extend_from_slice(b"true"),
        Json::Bool(false) => out.extend_from_slice(b"false"),
        Json::Number(number) => {
            if number.is_f64() {
                return Err(format!("{number} is not an integer"));
            }
            out.extend_from_slice(number.to_string().as_bytes());
        }
        Json::String(text) => string(text, out),
        Json::Array(items) => {
            out.push(b'[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(b',');
                }
                write(item, out)?;
            }
            out.push(b']');
        }
        Json::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
            out.push(b'{');
            for (at, key) in keys.into_iter().enumerate() {
                if at > 0 {
                    out.push(b',');
                }
                string(key, out);
                out.push(b':');
                write(&map[key], out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

fn string(text: &str, out: &mut Vec<u8>) {
    // serde_json's escaping of one string does not depend on any map's order.
    out.extend_from_slice(Json::String(text.to_string()).to_string().as_bytes());
}

#[cfg(test)]
mod tests {
    use super::canonical;
    use serde_json::json;

    #[test]
    fn keys_are_sorted_at_every_depth_and_nothing_is_spaced() {
        let value = json!({"b": [1, {"z": true, "a": null}], "a": "x\"y\n"});
        assert_eq!(
            String::from_utf8(canonical(&value).unwrap()).unwrap(),
            r#"{"a":"x\"y\n","b":[1,{"a":null,"z":true}]}"#
        );
    }

    #[test]
    fn the_order_keys_were_inserted_in_does_not_matter() {
        let mut one = serde_json::Map::new();
        one.insert("first".into(), json!(1));
        one.insert("second".into(), json!(2));
        let mut two = serde_json::Map::new();
        two.insert("second".into(), json!(2));
        two.insert("first".into(), json!(1));
        assert_eq!(
            canonical(&one.into()).unwrap(),
            canonical(&two.into()).unwrap()
        );
    }

    #[test]
    fn a_number_that_is_not_an_integer_is_refused() {
        assert!(canonical(&json!({"x": 1.5})).is_err());
        assert!(canonical(&json!({"x": -3})).is_ok());
    }
}

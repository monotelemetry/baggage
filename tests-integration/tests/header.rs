// Copyright 2026 MonoTelemetry Developers
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use baggage::Baggage;
use baggage::HeaderError;
use baggage::Property;

#[test]
fn normalizes_whitespace_without_trimming_escaped_spaces() {
    let bag = Baggage::extract([
        " \tuser = Am%c3%a9lie ; flag\t ; label = ; label = a%3bb ",
        "token=a=b==, empty= , space=%20a+b%20",
    ])
    .unwrap();

    assert_eq!(bag.get("user"), Some("Amélie"));
    assert_eq!(
        bag.properties("user").unwrap(),
        [
            Property::flag("flag"),
            Property::new("label", ""),
            Property::new("label", "a;b"),
        ]
    );
    assert_eq!(bag.get("token"), Some("a=b=="));
    assert_eq!(bag.get("empty"), Some(""));
    assert_eq!(bag.get("space"), Some(" a+b "));
    assert_eq!(
        bag.to_header().unwrap(),
        "user=Am%C3%A9lie;flag;label=;label=a%3Bb,token=a%3Db%3D%3D,empty=,space=%20a+b%20"
    );
}

#[test]
fn accepts_both_forms_of_equals_and_encodes_values_once() {
    let encoded = "token=a%3Db%3D%3D;tag=x%3Dy;literal=%253D";
    for input in ["token=a=b==;tag=x=y;literal=%253D", encoded] {
        let bag = Baggage::from_header(input).unwrap();
        assert_eq!(bag.get("token"), Some("a=b=="));
        assert_eq!(
            bag.properties("token").unwrap(),
            [Property::new("tag", "x=y"), Property::new("literal", "%3D")]
        );
        assert_eq!(bag.to_header().unwrap(), encoded);
    }
}

#[test]
fn escapes_delimiters_controls_and_unicode_once() {
    let mut bag = Baggage::new();
    bag.insert_with_properties(
        "x%2Cy",
        "%2C,;\"\\\r\n\0💼",
        [Property::new("note", "a,b;c%")],
    );
    let header = bag.to_header().unwrap();
    assert_eq!(
        header,
        "x%2Cy=%252C%2C%3B%22%5C%0D%0A%00%F0%9F%92%BC;note=a%2Cb%3Bc%25"
    );

    let parsed = Baggage::from_header(header).unwrap();
    assert_eq!(parsed.get("x%2Cy"), bag.get("x%2Cy"));
    assert_eq!(parsed.properties("x%2Cy"), bag.properties("x%2Cy"));
}

#[test]
fn rejects_malformed_members_without_losing_neighbors_or_prior_values() {
    for invalid in [
        "missing",
        "=bad",
        "a b=bad",
        "a:b=bad",
        "k=%",
        "k=%0",
        "k=%ZZ",
        "k=é",
        "k=a b",
        "k=\"a\"",
        "k=a\\b",
        "k=a\r\n",
        "k=x;",
        "k=x;=v",
        "k=x;prop=%g0",
    ] {
        let bag = Baggage::extract(["k=ok;old", invalid, "next=v"]).unwrap();
        assert_eq!(bag.to_header().unwrap(), "k=ok;old,next=v", "{invalid:?}");
    }
}

#[test]
fn replaces_invalid_utf8_in_values_and_properties() {
    let bag = Baggage::from_header("x=before%FFafter;note=%E2%82").unwrap();
    assert_eq!(bag.get("x"), Some("before\u{fffd}after"));
    assert_eq!(
        bag.properties("x").unwrap(),
        [Property::new("note", "\u{fffd}")]
    );
    assert_eq!(
        bag.to_header().unwrap(),
        "x=before%EF%BF%BDafter;note=%EF%BF%BD"
    );
}

#[test]
fn invalid_local_keys_cannot_introduce_header_fields_or_members() {
    for key in [
        "",
        "bad:",
        "trailing ",
        "a=b",
        "a,b",
        "a;b",
        "a\r\nx",
        "地区",
    ] {
        let mut bag = Baggage::from_iter([(key, "v")]);
        assert_eq!(bag.get(key), Some("v"));
        assert_eq!(bag.to_header(), Err(HeaderError::InvalidKey));
        bag.remove(key);
        bag.insert_with_properties("valid", "", [Property::flag(key)]);
        assert_eq!(bag.to_header(), Err(HeaderError::InvalidKey));
    }
}

#[test]
fn counts_members_across_header_lines_before_deduplication() {
    let mut local: Baggage = (0..63).map(|i| (format!("k{i}"), "x")).collect();
    let first = local.to_header().unwrap();
    let incoming = Baggage::extract([first.as_str(), "k0=replaced"]).unwrap();
    assert_eq!(incoming.get("k0"), Some("replaced"));
    assert_eq!(
        Baggage::extract([first.as_str(), "k0=replaced,extra=no"]),
        Err(HeaderError::TooManyMembers)
    );

    local.insert("last", "yes");
    let full = local.to_header().unwrap();
    assert_eq!(Baggage::from_header(&full).unwrap(), local);
    assert_eq!(
        Baggage::from_header(format!("{full},broken")),
        Err(HeaderError::TooManyMembers)
    );
    local.insert("extra", "no");
    assert_eq!(local.to_header(), Err(HeaderError::TooManyMembers));
}

#[test]
fn counts_encoded_bytes_including_commas_and_properties_without_cutting_members() {
    let first = format!("x={}", "a".repeat(8180));
    let second = "y=%20;p=1";
    let full = format!("{first},{second}");
    assert_eq!(full.len(), baggage::MAX_BYTES);
    let mut bag = Baggage::extract([first.as_str(), second]).unwrap();
    assert_eq!(bag.to_header().unwrap(), full);
    assert_eq!(Baggage::from_header(full.as_bytes()).unwrap(), bag);
    assert_eq!(
        Baggage::from_header(format!("{full}2")),
        Err(HeaderError::TooManyBytes)
    );
    assert_eq!(
        Baggage::extract([first.as_str(), "y=%20;p=12"]),
        Err(HeaderError::TooManyBytes)
    );
    bag.insert_with_properties("y", " ", [Property::new("p", "12")]);
    assert_eq!(bag.to_header(), Err(HeaderError::TooManyBytes));
}

#[test]
fn raw_fields_skip_invalid_members_and_keep_the_last_valid_properties() {
    let fields = [b"a=1;old,bad=\xff,broken".as_slice(), b"a=2;new,b=%FF"];
    let bag = Baggage::extract(fields).unwrap();
    assert_eq!(bag.to_header().unwrap(), "a=2;new,b=%EF%BF%BD");
}

#[test]
fn merge_preserves_existing_fields_and_encodes_only_missing_keys() {
    let bag = Baggage::from_header("query_id=q=1%2C2;flag;a=b=c,project_id=p1,user_id=U2").unwrap();
    let existing = [
        "app=web=1;v=x=y,user_id=U1".as_bytes(),
        "user_id = U7;first".as_bytes(),
    ];
    let merged = bag.merge_headers(existing).unwrap();
    assert_eq!(
        merged,
        "app=web=1;v=x=y,user_id=U1,user_id = U7;first,query_id=q%3D1%2C2;flag;a=b%3Dc,project_id=p1"
    );
    assert_eq!(bag.merge_headers([merged.as_bytes()]), None);
    let raw = "app=web=1;v=x=y,user_id=U1,user_id = U7;first";
    assert_eq!(Baggage::new().merge_headers(existing).as_deref(), Some(raw));
    let conflict = Baggage::new().with("user_id", "other");
    assert_eq!(conflict.merge_headers(existing).as_deref(), Some(raw));
    assert_eq!(conflict.merge_headers([raw.as_bytes()]), None);
    assert_eq!(
        bag.merge_headers([b"user_id="]).unwrap(),
        "user_id=,query_id=q%3D1%2C2;flag;a=b%3Dc,project_id=p1"
    );
    for invalid in [b"\xff".as_slice(), b"bad=one\r\n"] {
        assert_eq!(bag.merge_headers([invalid]), None);
    }
    assert_eq!(Baggage::new().merge_headers([] as [&str; 0]), None);
}

#[test]
fn merge_skips_invalid_local_keys_without_losing_other_members() {
    let local = Baggage::from_header("file_id=F42;flag")
        .unwrap()
        .with("bad key", "private")
        .with("a,b", "private")
        .with("tenant", "T1");
    assert_eq!(
        local.merge_headers([] as [&str; 0]).unwrap(),
        "file_id=F42;flag,tenant=T1"
    );
    let merged = local.merge_headers([b"tenant=T2;existing"]).unwrap();
    assert_eq!(merged, "tenant=T2;existing,file_id=F42;flag");
    assert_eq!(local.merge_headers([merged.as_bytes()]), None);
    assert_eq!(local.get("bad key"), Some("private"));
    assert_eq!(
        Baggage::new()
            .with("bad key", "x")
            .merge_headers([] as [&str; 0]),
        None
    );
}

#[test]
fn merge_leaves_existing_fields_untouched_when_the_merge_exceeds_either_limit() {
    let bag = Baggage::new().with("b", "2").with("a", "=");
    let existing: Baggage = (0..63).map(|i| (format!("k{i}"), "x")).collect();
    let full = existing.to_header().unwrap();
    assert_eq!(bag.merge_headers([full.as_bytes()]), None);

    let complete = existing.with("last", "64");
    assert_eq!(
        complete.merge_headers([""]),
        Some(complete.to_header().unwrap())
    );
    let duplicates = "x=1,".repeat(63) + "x=1";
    assert_eq!(bag.merge_headers([duplicates.as_bytes()]), None);
    let existing = format!("k={}", "a".repeat(baggage::MAX_BYTES - 6));
    assert_eq!(bag.merge_headers([existing.as_bytes()]), None);
    let fits = Baggage::new().with("b", "2");
    assert_eq!(
        fits.merge_headers([existing.as_bytes()]).unwrap(),
        format!("{existing},b=2")
    );
}

#[test]
fn merge_never_sends_partial_baggage_on_encoding_errors() {
    let mut bag = Baggage::new().with("a", "1");
    bag.insert_with_properties("b", "", [Property::flag("bad key")]);
    assert_eq!(bag.merge_headers([] as [&str; 0]), None);
    assert_eq!(bag.merge_headers([b"existing=ok"]), None);
    bag.insert("b", " ".repeat(2800));
    assert_eq!(bag.merge_headers([] as [&str; 0]), None);
}

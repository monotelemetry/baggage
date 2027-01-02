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
use baggage::Property;

#[test]
fn derived_snapshots_keep_their_sources_and_clear_replaced_properties() {
    static EMPTY: Baggage = Baggage::new();
    let key = String::from("id");
    let source = Baggage::from_header("id=1;opaque,region=eu;source=edge").unwrap();
    let updated = source.clone().with(&key, 2);
    let mut child = updated
        .clone()
        .with("stage", 3)
        .with("region", 4)
        .with("stage", 5);

    assert_eq!(
        source.to_header().unwrap(),
        "id=1;opaque,region=eu;source=edge"
    );
    assert_eq!(updated.to_header().unwrap(), "id=2,region=eu;source=edge");
    assert_eq!(child.to_header().unwrap(), "id=2,region=4,stage=5");
    assert_eq!(child.remove("region").as_deref(), Some("4"));
    assert_eq!(child.remove("missing"), None);
    assert_eq!(child.to_header().unwrap(), "id=2,stage=5");
    let mut single = EMPTY.clone().with("id", 1);
    assert_eq!(single.remove("id").as_deref(), Some("1"));
    assert_eq!(single, EMPTY);
}

#[test]
fn delta_updates_preserve_order_and_metadata_across_compaction() {
    let source = Baggage::from_header("a=1;x,b=2;y,c=3;z,d=4;keep").unwrap();
    let first = source.with("a", 5);
    assert_eq!(first.properties("a"), Some([].as_slice()));
    let mut bag = first.clone().with("b", 6).with("a", 7);
    assert_eq!(bag.get("a"), Some("7"));
    assert_eq!(bag.properties("b"), Some([].as_slice()));
    assert_eq!(bag.insert("c", "8").as_deref(), Some("3"));
    assert_eq!(bag.to_header().unwrap(), "a=7,b=6,c=8,d=4;keep");
    assert_eq!(first.to_header().unwrap(), "a=5,b=2;y,c=3;z,d=4;keep");

    bag.insert("e", "9");
    bag.insert("f", "10");
    assert_eq!(bag.insert("e", "11").as_deref(), Some("9"));
    let expected = Baggage::from_header("a=7,b=6,c=8,d=4;keep,e=11,f=10").unwrap();
    bag.retain(|_, _| true);
    assert_eq!(bag, expected);
    assert!(bag.iter().eq(expected.iter()));

    let mut removed = bag.clone();
    assert_eq!(removed.remove("e").as_deref(), Some("11"));
    assert_eq!(removed.to_header().unwrap(), "a=7,b=6,c=8,d=4;keep,f=10");
    bag.retain(|key, _| key != "b" && key != "e");
    assert_eq!(bag.to_header().unwrap(), "a=7,c=8,d=4;keep,f=10");
}

#[test]
fn branches_keep_their_own_replacements_and_properties() {
    let base = Baggage::from_header("a=1;keep,b=2,c=3").unwrap();
    let mut parent = base.with("d", 4).with("e", 5).with("b", 6);
    parent.extend_from(&Baggage::from_header("d=7;shared").unwrap());

    let mut child = parent.clone();
    child.extend_from(&Baggage::from_header("d=8;child").unwrap());
    assert_eq!(child.properties("d").unwrap(), [Property::flag("child")]);
    assert_eq!(child.insert("d", "9").as_deref(), Some("8"));
    child.extend([("f", "10")]);
    assert_eq!(child.to_header().unwrap(), "a=1;keep,b=6,c=3,d=9,e=5,f=10");
    assert_eq!(
        parent.to_header().unwrap(),
        "a=1;keep,b=6,c=3,d=7;shared,e=5"
    );
    assert_eq!(child.remove("b").as_deref(), Some("6"));
    assert_eq!(child.get("b"), None);
}

#[test]
fn displayed_values_preserve_utf8_across_multiple_writes() {
    for count in [0, 1, 7, 8, 85, 86] {
        let value = "界".repeat(count);
        let bag = Baggage::new()
            .with("single", &value)
            .with("prefix", format_args!("a{value}"))
            .with("suffix", format_args!("{value}b"))
            .with("wrapped", format_args!("a{value}b"));
        assert_eq!(bag.get("single"), Some(value.as_str()));
        assert_eq!(bag.get("prefix").unwrap(), format!("a{value}"));
        assert_eq!(bag.get("suffix").unwrap(), format!("{value}b"));
        assert_eq!(bag.get("wrapped").unwrap(), format!("a{value}b"));
    }
}

#[test]
fn merging_preserves_wire_metadata_and_equality_ignores_member_order() {
    let mut bag = Baggage::from_iter([("id", "1"), ("region", "eu")]);
    let other = Baggage::from_header("job=read;batch,id=2;opaque;label=,env=dev").unwrap();
    bag.extend_from(&other);
    assert_eq!(
        bag.to_header().unwrap(),
        "id=2;opaque;label=,region=eu,job=read;batch,env=dev"
    );
    assert_eq!(
        bag,
        Baggage::from_header("region=eu,job=read;batch,env=dev,id=2;opaque;label=").unwrap()
    );
    assert_ne!(bag, bag.clone().with("id", 2));
}

#[test]
fn serde_round_trips_only_string_pairs_in_map_order() {
    let bag = Baggage::from_header("id=1;opaque,job=load%20data").unwrap();
    let json = serde_json::to_value(&bag).unwrap();
    assert_eq!(json, serde_json::json!({"id": "1", "job": "load data"}));
    assert_eq!(
        serde_json::from_str::<Baggage>(&json.to_string()).unwrap(),
        bag.with("id", 1)
    );

    let duplicate: Baggage = serde_json::from_str(r#"{"id":"1","job":"read","id":"2"}"#).unwrap();
    assert_eq!(duplicate.to_header().unwrap(), "id=2,job=read");
    assert!(serde_json::from_str::<Baggage>(r#"{"id":1}"#).is_err());
}

#[test]
fn editing_a_snapshot_keeps_the_source_and_unrelated_metadata_intact() {
    let source = Baggage::from_header("region=fr;origin=edge,id=r1;opaque,debug=yes").unwrap();
    let mut child = source.clone();
    assert_eq!(child.insert("id", "r2").as_deref(), Some("r1"));
    assert_eq!(child.remove("debug").as_deref(), Some("yes"));
    child.extend([("stage", "read"), ("stage", "write")]);

    assert_eq!(
        source.to_header().unwrap(),
        "region=fr;origin=edge,id=r1;opaque,debug=yes"
    );
    assert_eq!(
        child.to_header().unwrap(),
        "region=fr;origin=edge,id=r2,stage=write"
    );
    child.retain(|key, _| key == "region");
    assert_eq!(
        child.properties("region").unwrap(),
        [Property::new("origin", "edge")]
    );
}

#[test]
fn borrowed_pairs_keep_insertion_order_and_leave_properties_intact() {
    let bag = Baggage::from_header("env=prod;source=edge,Env=dev,env=stage;internal").unwrap();
    let mut pairs = Vec::new();
    for (key, value) in &bag {
        pairs.push((key, value));
    }
    assert_eq!(pairs, [("env", "stage"), ("Env", "dev")]);
    assert_eq!(bag.to_header().unwrap(), "env=stage;internal,Env=dev");
}

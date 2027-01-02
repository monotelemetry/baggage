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
use baggage::propagation;
use scopes::Key;
use scopes::Scope;

#[test]
fn merge_preserves_local_fields_and_restores_the_outer_binding() {
    let outer = Scope::new().with(Baggage::from([("tenant", "local")]));
    let _outer = outer.enter();
    let received = propagation::receive(&outer, |key| {
        (key == "baggage").then_some(b"tenant=remote,file=42;flag".as_slice())
    });
    assert_eq!(Baggage::from_scope(&received).get("file"), Some("42"));
    assert_eq!(Baggage::from_scope(&outer).get("file"), None);
    {
        let _inner = received.enter();
        assert_eq!(Baggage::current().get("file"), Some("42"));
        assert_eq!(Baggage::current().get("tenant"), Some("local"));
        let (key, value) =
            propagation::inject(&received, |_| [b"tenant=existing".as_slice()]).unwrap();
        assert_eq!(key, "baggage");
        assert_eq!(value, "tenant=existing,file=42;flag");
        assert!(propagation::inject(&received, |_| [value.as_bytes()]).is_none());
    }
    assert_eq!(Baggage::current().get("file"), None);
}

#[test]
fn combine_repeated_headers_without_a_local_binding() {
    let scope = Scope::new();
    assert!(Baggage::from_scope(&scope).is_empty());
    let (_, header) = propagation::inject(&scope, |_| [b"a=1".as_slice(), b"b=2;flag"]).unwrap();
    assert_eq!(header, "a=1,b=2;flag");
    assert!(propagation::inject(&scope, |_| [header.as_bytes()]).is_none());
}

#[test]
fn binding_a_derived_snapshot_preserves_other_keys_and_restores_properties() {
    static REQUEST: Key<u32> = Key::new();
    let _request = Scope::bind(REQUEST.value(42));
    let _outer = Scope::bind(Baggage::from_header("id=old;tag,region=west;local,job=1").unwrap());
    {
        let _inner = Scope::bind(Baggage::current().with("id", "new"));
        let scope = Scope::current();
        assert_eq!(scope.get(&REQUEST), Some(&42));
        assert_eq!(
            propagation::inject(&scope, |_| None).unwrap().1,
            "id=new,region=west;local,job=1"
        );
    }
    {
        let _clear = Scope::bind(Baggage::UNSET);
        assert!(Baggage::current().is_empty());
        assert!(propagation::inject(&Scope::current(), |_| None).is_none());
        assert_eq!(REQUEST.get(), Some(42));
    }
    assert_eq!(
        Baggage::current().to_header().unwrap(),
        "id=old;tag,region=west;local,job=1"
    );
}

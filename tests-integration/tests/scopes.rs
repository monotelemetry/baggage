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
use scopes::Key;
use scopes::Scope;

#[test]
fn an_empty_binding_is_distinct_from_no_binding() {
    let _root = Scope::new().enter();
    assert_eq!(Baggage::current(), None);
    assert_eq!(Baggage::from_scope(&Scope::current()), None);
    {
        let _empty = Scope::bind(Baggage::new());
        let saved = Scope::current();
        assert_eq!(Baggage::current(), Some(Baggage::new()));
        {
            let _clear = Scope::bind(Baggage::UNSET);
            assert_eq!(Baggage::current(), None);
            assert_eq!(Baggage::from_scope(&Scope::current()), None);
            assert_eq!(Baggage::from_scope(&saved), Some(&Baggage::new()));
        }
        assert_eq!(Baggage::current(), Some(Baggage::new()));
    }
    assert_eq!(Baggage::current(), None);
}

#[test]
fn binding_a_derived_snapshot_preserves_other_keys_and_restores_properties() {
    static REQUEST: Key<u32> = Key::new();
    let _request = Scope::bind(REQUEST.value(42));
    let _outer = Scope::bind(Baggage::from_header("id=old;tag,region=west;local,job=1").unwrap());
    {
        let _inner = Scope::bind(Baggage::current().unwrap().with("id", "new"));
        let scope = Scope::current();
        assert_eq!(scope.get(&REQUEST), Some(&42));
        assert_eq!(
            Baggage::from_scope(&scope).unwrap().to_header().unwrap(),
            "id=new,region=west;local,job=1"
        );
    }
    {
        let _clear = Scope::bind(Baggage::UNSET);
        assert!(Baggage::current().is_none());
        assert!(Baggage::from_scope(&Scope::current()).is_none());
        assert_eq!(REQUEST.get(), Some(42));
    }
    assert_eq!(
        Baggage::current().unwrap().to_header().unwrap(),
        "id=old;tag,region=west;local,job=1"
    );
}

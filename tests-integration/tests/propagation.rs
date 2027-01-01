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
use scopes::Scope;

#[test]
fn merge_preserves_local_fields_and_restores_the_outer_binding() {
    let outer = Scope::new().with(Baggage::from([("tenant", "local")]));
    let _outer = outer.enter();
    let received = propagation::receive(&outer, |key| {
        (key == "baggage").then_some(b"tenant=remote,file=42;flag".as_slice())
    });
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

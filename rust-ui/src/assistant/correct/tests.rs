use super::*;

fn project() -> Project {
    let mut project = Project::new("Circuit");
    project.graph = Some(json!({"version":2,"parts":{"uno":"Uno Rev3"},"layout":{"uno":[60,30]},"wires":[]}));
    project
}

fn part(id: &str, kind: &str, x: i32) -> Value {
    let value = if kind == "Resistor" { "330" } else { "" };
    json!({"id":id,"kind":kind,"x":x,"y":21,"rotation":0,"value":value,"start":""})
}

fn wire(a: &str, b: &str) -> Value {
    json!({"a":a,"b":b})
}

fn wiring(parts: &[Value], remove: &[Value], disconnect: &[Value], connect: &[Value]) -> Value {
    json!({"summary":"Fixed","files":[],"action":"none","contact":0,
        "parts":parts,"remove":remove,"disconnect":disconnect,"connect":connect})
}

fn reply(parts: &[Value], connect: &[Value]) -> Value {
    let mut reply = wiring(parts, &[], &[], connect);
    (reply["summary"], reply["action"], reply["commands"]) = (json!("An LED"), json!("build"), json!([]));
    reply
}

/// The reply after a correction, and the data of the request for it.
fn corrected(reply: &Value, change: std::result::Result<Value, &str>) -> (Value, Option<Value>) {
    corrected_in(&project(), reply, change)
}

fn corrected_in(
    project: &Project,
    reply: &Value,
    change: std::result::Result<Value, &str>,
) -> (Value, Option<Value>) {
    let mut asked = None;
    let go = AtomicBool::default();
    let result = correct(project, false, &json!("Add an LED"), reply.to_string(), &go, |prompt| {
        let (guidance, data) = prompt.rsplit_once('\n').unwrap();
        assert_eq!(format!("{guidance}\n"), GUIDANCE);
        asked = Some(serde_json::from_str(data).unwrap());
        change.map(|change| change.to_string()).map_err(str::to_owned)
    });
    (serde_json::from_str(&result).unwrap(), asked)
}

#[test]
fn a_right_reply_costs_no_request() {
    let led = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "uno.GND")];
    let mut question = reply(&led, &[]);
    question["calculate"] = json!([{"states":[]}]);
    let mut odd = reply(&led, &wires);
    odd["action"] = json!("sample");
    // Badly placed is no mistake, and what is not about wiring cannot be corrected here.
    let stacked = reply(&[part("R1", "Resistor", 61), part("LED1", "LED", 61)], &wires);
    for reply in [reply(&led, &wires), stacked, reply(&[], &[]), question, odd] {
        let (same, asked) = corrected(&reply, Err("must not be sent"));
        assert_eq!((same, asked), (reply, None));
    }
}

#[test]
fn a_missing_resistor_is_added_and_the_rest_stays() {
    let first = reply(&[part("LED1", "LED", 531)], &[wire("uno.D8", "LED1.A"), wire("LED1.K", "uno.GND")]);
    let mut change = wiring(
        &[part("R1", "Resistor", 361)],
        &[],
        &[wire("LED1.A", "uno.D8")],
        &[wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A")],
    );
    change["summary"] = json!("Added R1");
    let (fixed, asked) = corrected(&first, Ok(change));
    let asked = asked.unwrap();
    assert_eq!(asked["request"], "Add an LED");
    assert!(asked["mistakes"][0]["error"].as_str().unwrap().contains(" mA"), "{asked}");
    assert_eq!(asked["library"], json!({"LED":["A","K"],"Resistor":["1","2"]}));
    assert!(asked["there"].is_null() && asked["project"].is_null());
    assert_eq!(
        (&fixed["summary"], &fixed["action"]),
        (&json!("An LED\n\nCorrected after a check: Added R1"), &json!("build"))
    );
    let (next, _) = project().response(&fixed.to_string(), false, true).unwrap().edit.unwrap();
    let graph = next.graph.unwrap();
    assert_eq!(graph["wires"], json!([["LED1.A", "R1.2"], ["LED1.K", "uno.GND"], ["R1.1", "uno.D8"]]));
    assert!(errors(&graph).is_empty());
}

#[test]
fn what_cannot_be_there_is_taken_out_and_named() {
    let parts = [part("R1", "Resistor", 361), part("LED1", "Lamp", 531)];
    let first = reply(&parts, &[wire("uno.D8", "R1.7"), wire("R1.2", "LED1.A"), wire("R1.1", "uno.D9")]);
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "GND")];
    let change = wiring(&[part("LED1", "LED", 531)], &[], &[], &wires);
    let (fixed, asked) = corrected(&first, Ok(change));
    let asked = asked.unwrap();
    assert_eq!(asked["proposed"], json!({"parts":[parts[0]],"connect":[wire("R1.1", "uno.D9")]}));
    let mistakes = asked["mistakes"].as_array().unwrap();
    assert_eq!((mistakes.len(), &mistakes[0]["part"]), (3, &parts[1]));
    assert!(mistakes[1]["error"].as_str().unwrap().contains("R1 has the pins 1, 2"), "{asked}");
    assert!(asked["library"].as_object().unwrap().len() > 10, "a wrong kind needs all of them");
    assert!(project().response(&fixed.to_string(), false, true).is_ok(), "{fixed}");
}

/// An LED on D8 without a resistor, and its correction.
fn dim() -> (Value, Value) {
    let first = reply(&[part("LED1", "LED", 531)], &[wire("D8", "LED1.A"), wire("LED1.K", "GND")]);
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A")];
    (first, wiring(&[part("R1", "Resistor", 361)], &[], &[wire("LED1.A", "uno.D8")], &wires))
}

#[test]
fn a_correction_that_does_not_help_changes_nothing() {
    let (first, _) = dim();
    let relay = [part("RLY1", "Relay", 531)];
    let supply = [wire("RLY1.VCC", "5V"), wire("RLY1.GND", "GND")];
    let refused = reply(&relay, &[supply.as_slice(), &[wire("D7", "RLY1.SIG")]].concat());
    let nothing = wiring(&[], &[], &[], &[]);
    let worse = wiring(&[part("LED2", "LED", 531)], &[], &[], &[wire("uno.D77", "LED2.A")]);
    for first in [first, refused] {
        for change in [Err("No connection"), Ok(json!("no wiring")), Ok(nothing.clone()), Ok(worse.clone())] {
            let (same, asked) = corrected(&first, change);
            assert!(same == first && asked.is_some(), "{same}");
        }
    }
    // The buzzer that the reply forgot does not disappear without a word.
    let mut lost = reply(&[], &[wire("BZ1.+", "D5")]);
    lost["files"] = json!([{"name":project().main(),"text":"void setup() {} void loop() {}"}]);
    assert_eq!(corrected(&lost, Ok(nothing)).0, lost);
}

#[test]
fn a_correction_takes_nothing_away() {
    let mut project = project();
    let led = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "uno.GND")];
    let led = project.response(&reply(&led, &wires).to_string(), false, true).unwrap();
    project.graph = led.edit.unwrap().0.graph;
    let mut second = part("LED2", "LED", 531);
    second["y"] = json!(221);
    let first = reply(&[second], &[wire("D9", "LED2.A"), wire("LED2.K", "GND")]);
    let resistor = part("R2", "Resistor", 361);
    let good = [wire("D9", "R2.1"), wire("R2.2", "LED2.A")];
    let cut = wire("LED2.A", "D9");
    for (change, helps) in [
        (wiring(std::slice::from_ref(&resistor), &[], std::slice::from_ref(&cut), &good), true),
        // Without the new part, without its connection, or with the parts of the user.
        (wiring(&[], &[json!("LED2")], &[], &[]), false),
        (wiring(&[], &[], std::slice::from_ref(&cut), &[]), false),
        (wiring(std::slice::from_ref(&resistor), &[json!("LED1")], std::slice::from_ref(&cut), &good), false),
        (wiring(std::slice::from_ref(&resistor), &[], &[cut.clone(), wire("uno.D8", "R1.1")], &good), false),
        (wiring(&[resistor.clone(), part("R1", "Resistor", 900)], &[], &[cut], &good), false),
    ] {
        let (result, asked) = corrected_in(&project, &first, Ok(change.clone()));
        assert_eq!(result != first, helps, "{change}");
        assert_eq!(asked.unwrap()["library"], json!({"LED":["A","K"],"Resistor":["1","2"]}));
    }
}

#[test]
fn code_and_wiring_keep_the_same_pins() {
    let (mut first, right) = dim();
    first["files"] =
        json!([{"name":project().main(),"text":"void setup() { pinMode(8, OUTPUT); } void loop() {}"}]);
    let mut other = right.clone();
    other["connect"][0]["a"] = json!("uno.D9");
    assert_eq!(corrected(&first, Ok(other)).0, first);
    let (fixed, asked) = corrected(&first, Ok(right));
    assert!(fixed != first && asked.unwrap()["files"].is_null());
    // The code would have to change with a pin that the board does not have.
    first["connect"][0]["a"] = json!("uno.D22");
    assert_eq!(corrected(&first, Err("must not be sent")), (first.clone(), None));
    // Without any wire the code shows which pins belong to the parts.
    first["connect"] = json!([]);
    assert_eq!(corrected(&first, Err("")).1.unwrap()["files"], first["files"]);
}

#[test]
fn what_means_nothing_is_left_out_without_a_request() {
    let led = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "uno.GND")];
    let mut first = reply(&led, &[&wires[..], &[wire("R1.1", "D8")]].concat());
    first["disconnect"] = json!([wire("uno.D8", "LED1.A")]);
    first["remove"] = json!(["LED9"]);
    let (fixed, asked) = corrected(&first, Err("must not be sent"));
    assert!(asked.is_none() && fixed["summary"] == first["summary"]);
    assert_eq!((&fixed["disconnect"], &fixed["remove"]), (&json!([]), &json!([])));
    assert_eq!(fixed["connect"].as_array().unwrap().len(), 3);
    assert!(project().response(&fixed.to_string(), false, true).is_ok());
    // In a circuit of the user something else could be meant, which only the user can say.
    let mut project = project();
    project.graph = project.response(&reply(&led, &wires).to_string(), false, true).unwrap().edit.unwrap().0.graph;
    let mut wrong = reply(&[part("R2", "Resistor", 700)], &[wire("D8", "R2.1"), wire("R2.2", "LED1.A")]);
    wrong["disconnect"] = json!([wire("uno.D8", "LED1.K")]);
    assert_eq!(corrected_in(&project, &wrong, Err("must not be sent")), (wrong, None));
}

#[test]
fn stop_and_odd_replies_send_nothing() {
    let (first, _) = dim();
    let send = |project: &Project, reply: &str, stop: bool| {
        let stop = AtomicBool::new(stop);
        correct(project, false, &json!("Go"), reply.into(), &stop, |_| panic!("sent"))
    };
    let twice = first.to_string().replacen('{', "{\"action\":\"none\",", 1);
    assert_eq!(send(&project(), &twice, false), twice);
    assert_eq!(send(&project(), &first.to_string(), true), first.to_string());
    let many: Vec<_> = (0..300).map(|i| part(&format!("R{i}"), "Resistor", 400)).collect();
    send(&project(), &reply(&many, &[]).to_string(), false);
}

#[test]
fn only_new_problems_count() {
    let mut project = project();
    // Together they already take more than the board can give.
    let leds: Vec<_> = (1..4).map(|i| part(&format!("LED{i}"), "LED", 531 + 200 * i)).collect();
    let wires = (1..4)
        .flat_map(|i| [wire(&format!("D{}", i + 1), &format!("LED{i}.A")), wire(&format!("LED{i}.K"), "GND")]);
    let old = reply(&leds, &wires.collect::<Vec<_>>());
    project.graph = project.response(&old.to_string(), false, true).unwrap().edit.unwrap().0.graph;
    assert!(errors(project.graph.as_ref().unwrap()).iter().any(|(text, _)| text.starts_with("All pins")));
    let more = reply(
        &[part("R1", "Resistor", 361), part("LED9", "LED", 1500)],
        &[wire("D9", "R1.1"), wire("R1.2", "LED9.A"), wire("LED9.K", "GND")],
    );
    assert_eq!(corrected_in(&project, &more, Err("must not be sent")), (more, None));
}

#[test]
fn open_ends_are_mistakes() {
    let led = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let ground = wire("LED1.K", "uno.GND");
    // The answer that nothing is missing does not help, neither here nor below.
    let half = reply(&led, &[wire("R1.2", "LED1.A"), ground.clone()]);
    let nothing = wiring(&[], &[], &[], &[]);
    let (same, asked) = corrected(&half, Ok(nothing.clone()));
    assert_eq!(same, half);
    assert_eq!(asked.unwrap()["mistakes"], json!([{"error":"R1.1 has no wire."}]));
    let (fixed, _) = corrected(&half, Ok(wiring(&[], &[], &[], &[wire("uno.D8", "R1.1")])));
    assert!(fixed != half);
    let nowhere = reply(&led, &[wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("", "uno.GND")]);
    let (same, asked) = corrected(&nowhere, Ok(nothing));
    assert_eq!(same, nowhere);
    // The part that the wire was for is named, because the wire does not do that.
    assert_eq!(asked.unwrap()["mistakes"][1], json!({"error":"LED1.K has no wire."}));
    assert!(corrected(&nowhere, Ok(wiring(&[], &[], &[], &[ground]))).0 != nowhere);
    // A resistor beside the wire that it belongs into limits nothing.
    let (first, mut change) = dim();
    change["connect"] = json!([wire("uno.D8", "R1.1")]);
    change["disconnect"] = json!([]);
    assert_eq!(corrected(&first, Ok(change)).0, first);
}

#[test]
fn a_part_that_is_listed_twice_stays_once() {
    let mut other = part("R1", "Resistor", 900);
    other["value"] = json!("470");
    let parts = [part("R1", "Resistor", 361), part("LED1", "LED", 531), other.clone()];
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "uno.GND")];
    let (fixed, asked) = corrected(&reply(&parts, &wires), Ok(wiring(&[], &[], &[], &[])));
    let asked = asked.unwrap();
    assert_eq!((&asked["mistakes"][0]["part"], &asked["mistakes"][1]), (&other, &Value::Null));
    assert_eq!(asked["proposed"]["parts"], json!(parts[..2]));
    assert_eq!(fixed["parts"], json!(parts[..2]));
    assert!(project().response(&fixed.to_string(), false, true).is_ok());
}

#[test]
fn a_new_part_can_get_the_name_that_its_wires_have() {
    let parts = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let first = reply(&parts, &[wire("uno.D8", "R1.1"), wire("R1.2", "LEDred.A"), wire("LEDred.K", "GND")]);
    let wires = [wire("R1.2", "LEDred.A"), wire("LEDred.K", "uno.GND")];
    let renamed = wiring(&[part("LEDred", "LED", 531)], &[json!("LED1")], &[], &wires);
    let (fixed, asked) = corrected(&first, Ok(renamed));
    assert_eq!(asked.unwrap()["mistakes"][2], json!({"error":"LED1 has no wire."}));
    assert_eq!(fixed["parts"], json!([parts[0], part("LEDred", "LED", 531)]));
    assert!(project().response(&fixed.to_string(), false, true).is_ok());
    // Another kind is no replacement, and neither is nothing.
    let buzzer = [wire("R1.2", "LEDred.+"), wire("LEDred.-", "uno.GND")];
    for (parts, wires) in [(&[part("LEDred", "Buzzer", 531)][..], &buzzer[..]), (&[], &[wire("R1.2", "GND")])] {
        assert_eq!(corrected(&first, Ok(wiring(parts, &[json!("LED1")], &[], wires))).0, first);
    }
}

#[test]
fn a_pin_without_a_name_is_a_mistake() {
    let led = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let mut first = reply(&led, &[wire("D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "uno")]);
    let ground = wiring(&[], &[], &[], &[wire("LED1.K", "uno.GND")]);
    assert!(corrected(&first, Ok(ground)).0 != first);
    first["files"] = json!([{"name":project().main(),"text":"void setup() {} void loop() {}"}]);
    assert_eq!(corrected(&first, Err("must not be sent")), (first.clone(), None));
}

#[test]
fn a_refused_part_can_get_another_name() {
    let mut project = project();
    let led = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "uno.GND")];
    project.graph = project.response(&reply(&led, &wires).to_string(), false, true).unwrap().edit.unwrap().0.graph;
    // The user has an LED with this ID.
    let taken = reply(&[part("LED1", "Buzzer", 900)], &[wire("D5", "LED1.+"), wire("LED1.-", "GND")]);
    let buzzer = [part("BZ1", "Buzzer", 900)];
    let both = [wire("D5", "BZ1.+"), wire("BZ1.-", "GND")];
    assert!(corrected_in(&project, &taken, Ok(wiring(&buzzer, &[], &[], &both))).0 != taken);
    assert_eq!(corrected_in(&project, &taken, Ok(wiring(&buzzer, &[], &[], &both[..1]))).0, taken);
    assert_eq!(corrected_in(&project, &taken, Ok(wiring(&[], &[], &[], &[]))).0, taken);
    let odd = reply(&[part("BZ.1", "Buzzer", 900)], &[wire("D5", "BZ.1.+"), wire("BZ.1.-", "GND")]);
    assert!(corrected_in(&project, &odd, Ok(wiring(&buzzer, &[], &[], &both))).0 != odd);
    // One ID for two different parts.
    let twice = [part("X1", "LED", 700), part("R2", "Resistor", 800), part("X1", "Buzzer", 900)];
    let lamp = [wire("D6", "R2.1"), wire("R2.2", "X1.A"), wire("X1.K", "GND")];
    let twice = reply(&twice, &[&lamp[..], &[wire("D5", "X1.+"), wire("X1.-", "GND")]].concat());
    assert!(corrected_in(&project, &twice, Ok(wiring(&buzzer, &[], &[], &both))).0 != twice);
    assert_eq!(corrected_in(&project, &twice, Ok(wiring(&[], &[], &[], &[]))).0, twice);
}

#[test]
fn no_part_and_no_connection_goes_missing() {
    // An LED without a resistor, and a servo.
    let servo = |id: &str| part(id, "Servo", 800);
    let power = |id: &str| [wire(&format!("{id}.VCC"), "5V"), wire(&format!("{id}.GND"), "GND")];
    let signal = |id: &str| wire(&format!("{id}.SIG"), "D9");
    let (lamp, right) = dim();
    let mut first = lamp.clone();
    first["parts"].as_array_mut().unwrap().push(servo("SV1"));
    first["connect"].as_array_mut().unwrap().extend([&power("SV1")[..], &[signal("SV1")]].concat());
    let again = |id: &str, wires: &[Value]| {
        let mut change = right.clone();
        change["remove"] = json!(["SV1"]);
        change["parts"].as_array_mut().unwrap().push(servo(id));
        change["connect"].as_array_mut().unwrap().extend_from_slice(wires);
        corrected(&first, Ok(change)).0 != first
    };
    for id in ["SV1", "SV2"] {
        assert!(!again(id, &[signal(id)]), "{id} lost its supply");
        assert!(again(id, &[&power(id)[..], &[signal(id)]].concat()), "{id}");
    }
    // Two wrong names need two right ones.
    let wrong = reply(&[servo("SV1")], &[signal("SV1"), wire("SV1.PLUS", "5V"), wire("SV1.MINUS", "GND")]);
    assert_eq!(corrected(&wrong, Ok(wiring(&[], &[], &[], &power("SV1")[..1]))).0, wrong);
    assert!(corrected(&wrong, Ok(wiring(&[], &[], &[], &power("SV1")))).0 != wrong);
    // A corrected LED does not stand for another one.
    let led = |id: &str, y: i32, color: &str| {
        let mut led = part(id, "LED", 531);
        (led["y"], led["value"]) = (json!(y), json!(color));
        led
    };
    let row = |r: &str, led: &str, pin: &str| {
        [
            wire(pin, &format!("{r}.1")),
            wire(&format!("{r}.2"), &format!("{led}.A")),
            wire(&format!("{led}.K"), "GND"),
        ]
    };
    let two = [part("R1", "Resistor", 361), led("LED1", 21, "red"), led("LED2", 121, "mauve")];
    let two = reply(&two, &row("R1", "LED1", "D8"));
    let one = wiring(&[led("LED2", 121, "red")], &[json!("LED1")], &[], &row("R1", "LED2", "D8")[1..]);
    assert_eq!(corrected(&two, Ok(one)).0, two);
}

#[test]
fn details_do_not_stop_a_right_correction() {
    let led = [part("R1", "Resistor", 361), part("LED1", "LED", 531)];
    let wires = [wire("uno.D8", "R1.1"), wire("R1.2", "LED1.A"), wire("LED1.K", "uno.GND")];
    // Antigravity leaves `start` out.
    let mut weak = reply(&led, &wires);
    weak["parts"][0]["value"] = json!("20");
    weak["parts"][0].as_object_mut().unwrap().remove("start");
    assert!(corrected(&weak, Ok(wiring(&led[..1], &[], &[], &[]))).0 != weak);
    // A wire that was for nothing needs no other one.
    let nothing = reply(&led, &[&wires[..], &[wire("uno.GND", "uno.GND2")]].concat());
    assert!(corrected(&nothing, Ok(wiring(&[], &[], &[], &[]))).0 != nothing);
    // A resistor that is bypassed is not right yet.
    let bypassed = reply(&led, &[wire("D8", "R1.7"), wires[1].clone(), wires[2].clone()]);
    assert_eq!(corrected(&bypassed, Ok(wiring(&[], &[], &[], &[wire("D8", "R1.2")]))).0, bypassed);
    assert!(corrected(&bypassed, Ok(wiring(&[], &[], &[], &wires[..1]))).0 != bypassed);
}

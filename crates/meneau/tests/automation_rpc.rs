//! Local JSON-RPC and semantic driving use the same committed frames.
#![cfg(feature = "automation")]
use meneau::{automation::execute, prelude::*, testing::TestSession};
use serde_json::{Value, json};

struct App {
    count: u32,
    #[cfg(feature = "ui-editing")]
    editor: Entity<TextFieldModel>,
    scroll: Entity<ScrollViewModel>,
}
impl View for App {
    fn view(&self, ui: &Ui<Self>) -> Node {
        let content = div()
            .size_full()
            .child(
                div()
                    .key("plus")
                    .w(140.)
                    .h(45.)
                    .accessibility(
                        Accessibility::new(AccessibilityRole::Button)
                            .label("Plus")
                            .value(self.count.to_string()),
                    )
                    .on_activate(ui.action(|model, tx| {
                        model.count += 1;
                        tx.notify();
                    })),
            )
            .child(
                scroll_view(&self.scroll)
                    .key("list")
                    .w(160.)
                    .h(100.)
                    .child(div().h(800.)),
            );
        #[cfg(feature = "ui-editing")]
        let content = content.child(text_field(&self.editor).key("editor").h(36.).w(220.));
        content.into_node()
    }
}
fn request(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
}
#[test]
fn rpc_checks_generation_drives_input_and_returns_committed_output() {
    let mut session = TestSession::new().unwrap();
    let id = session
        .open_view(|app| {
            app.new_entity(|cx| App {
                count: 0,
                #[cfg(feature = "ui-editing")]
                editor: cx.new_entity(|cx| TextFieldModel::new("", cx)),
                scroll: cx.new_entity(ScrollViewModel::new),
            })
        })
        .unwrap();
    let mut call = |method: &str, p| execute(&mut session, id, &request(method, p));
    let info = call("protocol_info", json!({}));
    assert_eq!(info["result"]["protocol_version"], 1);
    assert_eq!(info["result"]["host"], "headless");
    assert_eq!(
        info["result"]["delivery_phases"],
        json!(["dispatched", "committed"])
    );
    assert!(
        info["result"]["methods"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "protocol_info")
    );
    let roles = "Generic Window Group Button CheckBox RadioButton RadioGroup Switch Slider ProgressIndicator ComboBox SpinButton TextInput MultilineTextInput List ListItem TabList Tab TabPanel ScrollView ScrollBar Splitter MenuBar Menu MenuItem Tree TreeItem Grid Row ColumnHeader GridCell Tooltip Dialog Toolbar Label Heading Image Link Status Alert";
    assert_eq!(roles.split_whitespace().count(), 40);
    for role in roles.split_whitespace() {
        let result = call("find", json!({"role":role,"name":"deliberately absent"}));
        assert_eq!(result["error"]["code"], -32003, "{role}");
    }
    let tree = call("query_semantic_tree", json!({}));
    assert_eq!(tree["result"]["protocol_version"], 1);
    assert!(
        tree["result"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["key"] == "plus")
    );
    let generation = call("find", json!({"role":"button","name":"Plus"}))["result"]["generation"]
        .as_u64()
        .unwrap();
    assert_eq!(
        call("click", json!({"key":"plus","generation":generation+1}))["error"]["code"],
        -32005
    );
    let clicked = call("click", json!({"key":"plus","generation":generation}));
    assert_eq!(clicked["result"]["committed"], true);
    assert_eq!(clicked["result"]["delivery"], "committed");
    assert_eq!(
        call("assert_text", json!({"key":"plus","expected":"1"}))["result"],
        true
    );
    assert_eq!(
        call("assert_text", json!({"key":"plus","expected":"2"}))["error"]["code"],
        -32009
    );
    let report = call("assert_frame_report", json!({"full_scene_clones":0}));
    assert_eq!(report["result"]["full_scene_clones"], 0);
    assert!(report["result"]["damage"]["kind"].is_string());
    let scrolled = call("scroll", json!({"key":"list","y":-32}));
    assert_eq!(scrolled["result"]["committed"], true);
    assert_eq!(scrolled["result"]["delivery"], "committed");
    // Unbound key chord is rejected as NotActionable (-32006).
    let unbound = call("key_chord", json!({"chord":"Ctrl+Alt+Z"}));
    assert_eq!(unbound["error"]["code"], -32006);
    #[cfg(feature = "ui-editing")]
    {
        let typed = call("type_ime", json!({"key":"editor","text":"编辑"}));
        assert_eq!(typed["result"]["committed"], true);
        assert_eq!(typed["result"]["delivery"], "committed");
        assert_eq!(
            call("assert_text", json!({"key":"editor","expected":"编辑"}))["result"],
            true
        );
        let backspaced = call("key_chord", json!({"chord":"Backspace"}));
        assert_eq!(backspaced["result"]["committed"], true);
        assert_eq!(backspaced["result"]["delivery"], "committed");
        assert_eq!(
            call("assert_text", json!({"key":"editor","expected":"编"}))["result"],
            true
        );
    }
    assert!(
        call("screenshot_png", json!({}))["result"]["png"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo")
    );
    assert_eq!(
        call("find", json!({"key":"nowhere"}))["error"]["code"],
        -32003
    );
    assert_eq!(call("read_file", json!({}))["error"]["code"], -32601);
    assert_eq!(
        call("click", json!({"key":"plus","role":"Button"}))["error"]["code"],
        -32602
    );
    session.close(id).unwrap();
    assert_eq!(
        execute(&mut session, id, &request("query_semantic_tree", json!({})))["error"]["code"],
        -32002
    );
}

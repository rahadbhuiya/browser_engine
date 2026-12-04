use super::bytecode::{Compiler, Value};
use super::lexer::JsLexer;
use super::parser::JsParser;
use super::vm::VM;
use crate::dom::{Dom, NodeType};

pub fn execute_js_on_dom(script: &str, dom: &mut Dom) {
    let tokens = JsLexer::new(script).tokenize();
    let program = JsParser::new(tokens).parse();
    let chunk = Compiler::new().compile(&program);

    let mut vm = VM::new();
    let dom_ptr_val = dom as *mut Dom as usize;

    vm.register_native_fn("addEventListener", move |_vm, args| {
        if args.len() >= 2 {
            let event_type = args[0].to_string();
            let handler_desc = args[1].to_string();
            let use_capture = if args.len() >= 3 {
                match &args[2] {
                    Value::Boolean(b) => *b,
                    _ => false,
                }
            } else {
                false
            };
            println!(
                "JS Event: Registered listener for '{}' (capture={}) -> {}",
                event_type, use_capture, handler_desc
            );
        }
        Value::Undefined
    });

    vm.register_native_fn("removeEventListener", move |_vm, args| {
        if !args.is_empty() {
            println!("JS Event: Removed listener for '{}'", args[0].to_string());
        }
        Value::Undefined
    });

    vm.register_native_fn("dispatchEvent", move |_vm, args| {
        if !args.is_empty() {
            let ev_type = args[0].to_string();
            println!("JS Event: Dispatched custom event '{}'", ev_type);
            return Value::Boolean(true);
        }
        Value::Boolean(false)
    });

    vm.register_native_fn("submitForm", move |_vm, args| {
        if !args.is_empty() {
            let target_id = args[0].to_string();
            unsafe {
                let dom_ref = &mut *(dom_ptr_val as *mut Dom);
                if let Some(idx) = dom_ref.get_element_by_id(&target_id) {
                    println!("JS Form: Submitting form #{}", target_id);
                    let mgr = crate::dom::FormManager::new();
                    if let Ok(payload) = crate::dom::build_form_submission(
                        dom_ref,
                        idx,
                        &mgr,
                        "https://example.com/",
                    ) {
                        return Value::String(payload.target_url);
                    }
                }
            }
        }
        Value::Undefined
    });

    vm.register_native_fn("playMedia", move |_vm, args| {
        if !args.is_empty() {
            let target_id = args[0].to_string();
            println!("JS Media: play() called on #{}", target_id);
            return Value::Boolean(true);
        }
        Value::Boolean(false)
    });

    vm.register_native_fn("pauseMedia", move |_vm, args| {
        if !args.is_empty() {
            let target_id = args[0].to_string();
            println!("JS Media: pause() called on #{}", target_id);
            return Value::Boolean(true);
        }
        Value::Boolean(false)
    });

    vm.register_native_fn("seekMedia", move |_vm, args| {
        if args.len() >= 2 {
            let target_id = args[0].to_string();
            let target_time = match &args[1] {
                Value::Number(n) => *n,
                _ => 0.0,
            };
            println!("JS Media: seek(#{}, {}s)", target_id, target_time);
            return Value::Number(target_time);
        }
        Value::Undefined
    });

    vm.register_native_fn("setTimeout", move |_vm, args| {
        if args.len() >= 2 {
            println!(
                "JS Timer: Scheduled callback for {} ms",
                args[1].to_string()
            );
        }
        Value::Number(1.0)
    });

    vm.register_native_fn("fetch", move |_vm, args| {
        if !args.is_empty() {
            let url = args[0].to_string();
            println!("JS fetch API requested: {}", url);
            if let Ok(resp) = crate::net::fetch(&url) {
                return Value::String(resp.body_as_string());
            }
        }
        Value::Undefined
    });

    vm.register_native_fn("getContext", move |_vm, args| {
        if !args.is_empty() && args[0].to_string() == "2d" {
            println!("Canvas 2D: Context 2D initialized");
            return Value::String("CanvasRenderingContext2D".to_string());
        }
        Value::Undefined
    });

    vm.register_native_fn("fillRect", move |_vm, args| {
        if args.len() >= 4 {
            println!(
                "Canvas 2D fillRect(x={}, y={}, w={}, h={})",
                args[0].to_string(),
                args[1].to_string(),
                args[2].to_string(),
                args[3].to_string()
            );
        }
        Value::Undefined
    });

    vm.register_native_fn("Worker", move |_vm, args| {
        if !args.is_empty() {
            let script_url = args[0].to_string();
            println!("WebWorker: Spawning worker thread for {}", script_url);
            return Value::String(format!("Worker({})", script_url));
        }
        Value::Undefined
    });

    vm.register_native_fn("postMessage", move |_vm, args| {
        if !args.is_empty() {
            println!("WebWorker postMessage: {}", args[0].to_string());
        }
        Value::Undefined
    });

    vm.register_native_fn("setElementText", move |_vm, args| {
        if args.len() >= 2 {
            let target_id = args[0].to_string();
            let new_text = args[1].to_string();
            unsafe {
                let dom_ref = &mut *(dom_ptr_val as *mut Dom);
                for i in 0..dom_ref.nodes.len() {
                    let is_match = match &dom_ref.nodes[i].node_type {
                        NodeType::Element(el) => el.id.as_deref() == Some(&target_id),
                        _ => false,
                    };
                    if is_match {
                        if !dom_ref.nodes[i].children.is_empty() {
                            let child_idx = dom_ref.nodes[i].children[0];
                            dom_ref.nodes[child_idx].node_type = NodeType::Text(new_text.clone());
                        } else {
                            let new_idx = dom_ref.nodes.len();
                            dom_ref.nodes.push(crate::dom::DomNode {
                                node_type: NodeType::Text(new_text.clone()),
                                parent: Some(i),
                                children: vec![],
                            });
                            dom_ref.nodes[i].children.push(new_idx);
                        }
                        break;
                    }
                }
            }
        }
        Value::Undefined
    });

    vm.globals.insert(
        "document".to_string(),
        Value::String("__document__".to_string()),
    );
    vm.globals.insert(
        "window".to_string(),
        Value::String("__window__".to_string()),
    );

    vm.register_native_fn("document.getElementById", move |_vm, args| {
        if let Some(id_val) = args.first() {
            let target_id = id_val.to_string();
            unsafe {
                let dom_ref = &*(dom_ptr_val as *const Dom);
                if let Some(idx) = dom_ref.get_element_by_id(&target_id) {
                    return Value::DomNode(idx);
                }
            }
        }
        Value::Null
    });

    vm.register_native_fn("document.querySelector", move |_vm, args| {
        if let Some(sel_val) = args.first() {
            let sel = sel_val.to_string();
            unsafe {
                let dom_ref = &*(dom_ptr_val as *const Dom);
                if let Some(idx) = query_selector_first(dom_ref, &sel) {
                    return Value::DomNode(idx);
                }
            }
        }
        Value::Null
    });

    vm.register_native_fn("document.querySelectorAll", move |_vm, args| {
        if let Some(sel_val) = args.first() {
            let sel = sel_val.to_string();
            unsafe {
                let dom_ref = &*(dom_ptr_val as *const Dom);
                return Value::NodeList(query_selector_all(dom_ref, &sel));
            }
        }
        Value::NodeList(Vec::new())
    });

    vm.register_native_fn("window.matchMedia", move |_vm, args| {
        let media = args.first().map(|a| a.to_string()).unwrap_or_default();
        let matches = eval_match_media(&media, 1280.0);
        Value::MediaQueryList { matches, media }
    });

    vm.register_native_fn("classList.add", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(cls)) = (args.first(), args.get(1)) {
            let class_name = cls.to_string();
            unsafe {
                let dom_ref = &mut *(dom_ptr_val as *mut Dom);
                dom_class_add(dom_ref, *id, &class_name);
            }
        }
        Value::Undefined
    });

    vm.register_native_fn("classList.remove", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(cls)) = (args.first(), args.get(1)) {
            let class_name = cls.to_string();
            unsafe {
                let dom_ref = &mut *(dom_ptr_val as *mut Dom);
                dom_class_remove(dom_ref, *id, &class_name);
            }
        }
        Value::Undefined
    });

    vm.register_native_fn("classList.toggle", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(cls)) = (args.first(), args.get(1)) {
            let class_name = cls.to_string();
            unsafe {
                let dom_ref = &mut *(dom_ptr_val as *mut Dom);
                return Value::Boolean(dom_class_toggle(dom_ref, *id, &class_name));
            }
        }
        Value::Boolean(false)
    });

    vm.register_native_fn("classList.contains", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(cls)) = (args.first(), args.get(1)) {
            let class_name = cls.to_string();
            unsafe {
                let dom_ref = &*(dom_ptr_val as *const Dom);
                return Value::Boolean(dom_class_contains(dom_ref, *id, &class_name));
            }
        }
        Value::Boolean(false)
    });

    vm.register_native_fn("el.setAttribute", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(attr), Some(val)) =
            (args.first(), args.get(1), args.get(2))
        {
            let attr_name = attr.to_string();
            let attr_val = val.to_string();
            unsafe {
                let dom_ref = &mut *(dom_ptr_val as *mut Dom);
                if let Some(NodeType::Element(el)) =
                    dom_ref.nodes.get_mut(*id).map(|n| &mut n.node_type)
                {
                    if attr_name == "id" {
                        el.id = Some(attr_val.clone());
                    } else if attr_name == "class" {
                        el.classes = attr_val.split_whitespace().map(|s| s.to_string()).collect();
                    }
                    set_dom_attr(el, &attr_name, attr_val);
                }
            }
        }
        Value::Undefined
    });

    vm.register_native_fn("el.getAttribute", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(attr)) = (args.first(), args.get(1)) {
            let attr_name = attr.to_string();
            unsafe {
                let dom_ref = &*(dom_ptr_val as *const Dom);
                if let Some(NodeType::Element(el)) = dom_ref.nodes.get(*id).map(|n| &n.node_type) {
                    if let Some(v) = el.get_attribute(&attr_name) {
                        return Value::String(v.to_string());
                    }
                }
            }
        }
        Value::Null
    });

    vm.register_native_fn("el.removeAttribute", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(attr)) = (args.first(), args.get(1)) {
            let attr_name = attr.to_string();
            unsafe {
                let dom_ref = &mut *(dom_ptr_val as *mut Dom);
                if let Some(NodeType::Element(el)) =
                    dom_ref.nodes.get_mut(*id).map(|n| &mut n.node_type)
                {
                    remove_dom_attr(el, &attr_name);
                    if attr_name == "class" {
                        el.classes.clear();
                    } else if attr_name == "id" {
                        el.id = None;
                    }
                }
            }
        }
        Value::Undefined
    });

    vm.register_native_fn("el.addEventListener", move |_vm, args| {
        if let (Some(Value::DomNode(id)), Some(ev)) = (args.first(), args.get(1)) {
            println!("JS Element #{}: registered '{}' listener", id, ev);
        }
        Value::Undefined
    });

    vm.run(&chunk);
}

fn matches_simple_selector(el: &crate::dom::ElementData, sel: &str) -> bool {
    let s = sel.trim();
    if s.is_empty() {
        return false;
    }
    if let Some(id) = s.strip_prefix('#') {
        return el.id.as_deref() == Some(id);
    }
    if let Some(cls) = s.strip_prefix('.') {
        return el.classes.iter().any(|c| c == cls);
    }
    if s.starts_with('[') && s.ends_with(']') {
        let inner = &s[1..s.len() - 1];
        if let Some((k, v)) = inner.split_once('=') {
            let clean_v = v.trim().trim_matches('"').trim_matches('\'');
            return el.get_attribute(k.trim()) == Some(clean_v);
        }
        return el.get_attribute(inner.trim()).is_some();
    }
    if let Some((tag, cls)) = s.split_once('.') {
        return el.tag.eq_ignore_ascii_case(tag) && el.classes.iter().any(|c| c == cls);
    }
    if let Some((tag, id)) = s.split_once('#') {
        return el.tag.eq_ignore_ascii_case(tag) && el.id.as_deref() == Some(id);
    }
    el.tag.eq_ignore_ascii_case(s)
}

pub fn query_selector_all(dom: &Dom, selector: &str) -> Vec<usize> {
    let mut results = Vec::new();
    let parts: Vec<&str> = selector
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    for (idx, node) in dom.nodes.iter().enumerate() {
        if let NodeType::Element(el) = &node.node_type {
            if parts.iter().any(|p| {
                let last = p.split_whitespace().last().unwrap_or(p);
                matches_simple_selector(el, last)
            }) {
                results.push(idx);
            }
        }
    }
    results
}

pub fn query_selector_first(dom: &Dom, selector: &str) -> Option<usize> {
    query_selector_all(dom, selector).into_iter().next()
}

pub fn dom_class_contains(dom: &Dom, node_id: usize, cls: &str) -> bool {
    matches!(
        dom.nodes.get(node_id).map(|n| &n.node_type),
        Some(NodeType::Element(el)) if el.classes.iter().any(|c| c == cls)
    )
}

pub fn dom_class_add(dom: &mut Dom, node_id: usize, cls: &str) {
    if let Some(NodeType::Element(el)) = dom.nodes.get_mut(node_id).map(|n| &mut n.node_type) {
        if !el.classes.iter().any(|c| c == cls) {
            el.classes.push(cls.to_string());
            let joined = el.classes.join(" ");
            set_dom_attr(el, "class", joined);
        }
    }
}

pub fn dom_class_remove(dom: &mut Dom, node_id: usize, cls: &str) {
    if let Some(NodeType::Element(el)) = dom.nodes.get_mut(node_id).map(|n| &mut n.node_type) {
        el.classes.retain(|c| c != cls);
        let joined = el.classes.join(" ");
        set_dom_attr(el, "class", joined);
    }
}

pub fn dom_class_toggle(dom: &mut Dom, node_id: usize, cls: &str) -> bool {
    if dom_class_contains(dom, node_id, cls) {
        dom_class_remove(dom, node_id, cls);
        false
    } else {
        dom_class_add(dom, node_id, cls);
        true
    }
}

pub fn eval_match_media(query: &str, viewport_width: f32) -> bool {
    let q = query.to_ascii_lowercase();
    if q.contains("prefers-color-scheme: dark") {
        return true;
    }
    if let Some(rest) = q.split("min-width:").nth(1) {
        if let Some(num) = rest
            .split("px")
            .next()
            .and_then(|s| s.trim().parse::<f32>().ok())
        {
            return viewport_width >= num;
        }
    }
    if let Some(rest) = q.split("max-width:").nth(1) {
        if let Some(num) = rest
            .split("px")
            .next()
            .and_then(|s| s.trim().parse::<f32>().ok())
        {
            return viewport_width <= num;
        }
    }
    false
}

/// Phase 6.3: Hydrates GitHub/Wikipedia-style mobile menus and off-canvas drawers
/// so they remain safely hidden at initial load until toggled by user interaction.
pub fn hydrate_navigation_menus(dom: &mut Dom, viewport_width: f32) {
    let is_desktop = eval_match_media("(min-width: 768px)", viewport_width);
    if !is_desktop {
        return;
    }
    let drawer_ids: Vec<usize> = dom
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(idx, node)| {
            if let NodeType::Element(el) = &node.node_type {
                let is_drawer = el.classes.iter().any(|c| {
                    matches!(
                        c.as_str(),
                        "js-header-menu"
                            | "HeaderMenu"
                            | "vector-dropdown-content"
                            | "mobile-menu"
                            | "off-canvas-drawer"
                    )
                });
                if is_drawer {
                    return Some(idx);
                }
            }
            None
        })
        .collect();

    for id in drawer_ids {
        if let Some(NodeType::Element(el)) = dom.nodes.get_mut(id).map(|n| &mut n.node_type) {
            if el.get_attribute("aria-expanded") != Some("true") {
                if el.get_attribute("aria-hidden").is_none() {
                    set_dom_attr(el, "aria-hidden", "true".to_string());
                }
                if !el.classes.iter().any(|c| c == "d-none") {
                    el.classes.push("d-none".to_string());
                    let joined = el.classes.join(" ");
                    set_dom_attr(el, "class", joined);
                }
            }
        }
    }
}

/// Toggles a hydrated navigation menu/drawer element when clicked by the user.
pub fn toggle_navigation_drawer(dom: &mut Dom, selector: &str) -> bool {
    if let Some(id) = query_selector_first(dom, selector) {
        let now_hidden = dom_class_toggle(dom, id, "d-none");
        if let Some(NodeType::Element(el)) = dom.nodes.get_mut(id).map(|n| &mut n.node_type) {
            set_dom_attr(
                el,
                "aria-hidden",
                if now_hidden { "true" } else { "false" }.to_string(),
            );
            set_dom_attr(
                el,
                "aria-expanded",
                if now_hidden { "false" } else { "true" }.to_string(),
            );
        }
        return !now_hidden;
    }
    false
}

fn set_dom_attr(el: &mut crate::dom::ElementData, key: &str, val: String) {
    if let Some((_, existing)) = el.attributes.iter_mut().find(|(k, _)| k == key) {
        *existing = val;
    } else {
        el.attributes.push((key.to_string(), val));
    }
}

fn remove_dom_attr(el: &mut crate::dom::ElementData, key: &str) {
    el.attributes.retain(|(k, _)| k != key);
}

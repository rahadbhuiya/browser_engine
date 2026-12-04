#![allow(dead_code)]

pub mod ast;
pub mod bytecode;
pub mod dom_bindings;
pub mod gc;
pub mod lexer;
pub mod parser;
pub mod runtime;
pub mod vm;
pub mod worker;

pub use bytecode::{Compiler, Value};
pub use dom_bindings::execute_js_on_dom;
pub use lexer::JsLexer;
pub use parser::JsParser;
pub use runtime::JsRuntime;
pub use vm::VM;
pub use worker::WebWorker;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::{build_dom, NodeType};
    use crate::html::Tokenizer;

    #[test]
    fn test_lexer_and_parser() {
        let code = "var x = 10 + 20; if (x > 15) { x = 100; }";
        let tokens = JsLexer::new(code).tokenize();
        let program = JsParser::new(tokens).parse();
        assert_eq!(program.body.len(), 2);
    }

    #[test]
    fn test_vm_execution() {
        let code = "var a = 5; var b = 10; var c = a + b;";
        let tokens = JsLexer::new(code).tokenize();
        let program = JsParser::new(tokens).parse();
        let chunk = Compiler::new().compile(&program);
        let mut vm = VM::new();
        vm.run(&chunk);
        assert_eq!(vm.globals.get("c"), Some(&Value::Number(15.0)));
    }

    #[test]
    fn test_dom_mutation_from_js() {
        let html = r#"<html><body><h1 id="header">Old Title</h1></body></html>"#;
        let tokens = Tokenizer::new(html).tokenize();
        let mut dom = build_dom(tokens);

        let script = r#"setElementText("header", "New Updated Title");"#;
        execute_js_on_dom(script, &mut dom);

        let mut found_updated_text = false;
        for node in &dom.nodes {
            if let NodeType::Text(t) = &node.node_type {
                if t == "New Updated Title" {
                    found_updated_text = true;
                    break;
                }
            }
        }
        assert!(found_updated_text);
    }

    #[test]
    fn test_web_apis_timers_events_fetch() {
        let html = r#"<html><body><h1 id="header">Title</h1></body></html>"#;
        let mut dom = build_dom(Tokenizer::new(html).tokenize());

        let script = r#"
            addEventListener("click", 1);
            setTimeout(1, 100);
        "#;
        execute_js_on_dom(script, &mut dom);
    }

    #[test]
    fn test_canvas_2d_api() {
        let html =
            r#"<html><body><canvas id="myCanvas" width="200" height="100"></canvas></body></html>"#;
        let mut dom = build_dom(Tokenizer::new(html).tokenize());

        let script = r#"
            getContext("2d");
            fillRect(10, 20, 100, 50);
        "#;
        execute_js_on_dom(script, &mut dom);
    }

    #[test]
    fn test_web_worker_multithreading() {
        let worker = WebWorker::new("worker.js");
        assert!(worker.post_message("task_data").is_ok());
        let mut response = None;
        for _ in 0..50 {
            if let Some(res) = worker.try_recv() {
                response = Some(res);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(response, Some("processed: task_data".to_string()));
    }

    #[test]
    fn test_js_runtime_execution() {
        let html = r#"<html><body><h1 id="title">Initial</h1><script>setElementText("title", "Updated by JsRuntime");</script></body></html>"#;
        let mut dom = build_dom(Tokenizer::new(html).tokenize());

        let scripts = JsRuntime::extract_scripts(&dom);
        assert_eq!(scripts.len(), 1);

        let mut runtime = JsRuntime::new();
        assert!(runtime.execute(&scripts[0], &mut dom).is_ok());

        let mut found = false;
        for node in &dom.nodes {
            if let NodeType::Text(t) = &node.node_type {
                if t == "Updated by JsRuntime" {
                    found = true;
                    break;
                }
            }
        }
        assert!(found);
    }

    #[test]
    fn test_svg_rasterizer_shapes_and_paths() {
        let svg = r##"<svg width="32" height="32" viewBox="0 0 32 32">
            <rect x="2" y="2" width="28" height="28" fill="#1e293b" />
            <g transform="translate(2, 2)">
                <circle cx="14" cy="14" r="8" fill="#22c55e" />
                <polygon points="14,4 22,20 6,20" fill="#ffffff" />
            </g>
            <path d="M 4 28 Q 16 18 28 28 L 28 30 Z" fill="#3b82f6" />
        </svg>"##;

        let mut cache = crate::render::ImageCache::new();
        let img = cache
            .load_from_memory("https://example.com/icon.svg", svg.as_bytes())
            .expect("SVG should rasterize cleanly");
        assert_eq!(img.width, 32);
        assert_eq!(img.height, 32);
        assert_eq!(img.rgba.len(), 32 * 32 * 4);
        assert!(img.rgba.iter().any(|&a| a > 0));
    }

    #[test]
    fn test_dom_query_classlist_attributes_and_match_media() {
        let html = r#"<html><body>
            <div id="app" class="shell">
                <button class="btn primary">Menu</button>
                <button class="btn">Close</button>
            </div>
        </body></html>"#;
        let mut dom = build_dom(Tokenizer::new(html).tokenize());

        let script = r#"
            var app = document.getElementById("app");
            app.classList.add("hydrated");
            app.setAttribute("data-theme", "dark");

            var primaryBtn = document.querySelector(".primary");
            primaryBtn.classList.toggle("active");
            primaryBtn.classList.remove("btn");

            var buttons = document.querySelectorAll("button");
            var mqDesktop = window.matchMedia("(min-width: 768px)");
            if (mqDesktop.matches) {
                app.classList.add("desktop");
            }
        "#;
        execute_js_on_dom(script, &mut dom);

        let app_id = dom.get_element_by_id("app").unwrap();
        assert!(dom_bindings::dom_class_contains(&dom, app_id, "hydrated"));
        assert!(dom_bindings::dom_class_contains(&dom, app_id, "desktop"));
        if let NodeType::Element(el) = &dom.nodes[app_id].node_type {
            assert_eq!(el.get_attribute("data-theme"), Some("dark"));
        } else {
            panic!("Expected element");
        }

        let btn_id = dom_bindings::query_selector_first(&dom, ".primary").unwrap();
        assert!(dom_bindings::dom_class_contains(&dom, btn_id, "active"));
        assert!(!dom_bindings::dom_class_contains(&dom, btn_id, "btn"));
    }

    #[test]
    fn test_navigation_menu_hydration_and_toggle() {
        let html = r#"<html><body>
            <nav class="js-header-menu">Mobile Nav</nav>
            <div class="vector-dropdown-content">Wiki Tools</div>
        </body></html>"#;
        let mut dom = build_dom(Tokenizer::new(html).tokenize());

        dom_bindings::hydrate_navigation_menus(&mut dom, 1280.0);
        let nav_id = dom_bindings::query_selector_first(&dom, ".js-header-menu").unwrap();
        let wiki_id = dom_bindings::query_selector_first(&dom, ".vector-dropdown-content").unwrap();
        assert!(dom_bindings::dom_class_contains(&dom, nav_id, "d-none"));
        assert!(dom_bindings::dom_class_contains(&dom, wiki_id, "d-none"));

        let opened = dom_bindings::toggle_navigation_drawer(&mut dom, ".js-header-menu");
        assert!(opened);
        assert!(!dom_bindings::dom_class_contains(&dom, nav_id, "d-none"));

        let closed = dom_bindings::toggle_navigation_drawer(&mut dom, ".js-header-menu");
        assert!(!closed);
        assert!(dom_bindings::dom_class_contains(&dom, nav_id, "d-none"));
    }

    #[test]
    fn test_closures_arrow_functions_arrays_and_objects() {
        let code = r#"
            const makeAdder = (x) => (y) => x + y;
            const add10 = makeAdder(10);
            let sum = add10(5);

            const nums = [1, 2, 3, 4];
            const doubled = nums.map(n => n * 2);
            const big = doubled.filter(n => n > 4);
            let total = 0;
            for (let i = 0; i < big.length; i = i + 1) {
                total = total + big[i];
            }

            const obj = { count: sum + total };
            obj.count = obj.count + 1;
            const finalVal = obj.count;
        "#;
        let program = JsParser::new(JsLexer::new(code).tokenize()).parse();
        let chunk = Compiler::new().compile(&program);
        let mut vm = VM::new();
        vm.run(&chunk);
        assert_eq!(vm.globals.get("sum"), Some(&Value::Number(15.0)));
        assert_eq!(vm.globals.get("total"), Some(&Value::Number(14.0)));
        assert_eq!(vm.globals.get("finalVal"), Some(&Value::Number(30.0)));
    }

    #[test]
    fn test_promise_microtasks_and_dom_mutation_bubbling() {
        let html = r#"<html><body><div id="root"></div></body></html>"#;
        let mut dom = build_dom(Tokenizer::new(html).tokenize());

        let script = r#"
            const root = document.getElementById("root");
            const child = document.createElement("span");
            child.setAttribute("id", "child-el");
            child.textContent = "initial";
            root.appendChild(child);

            let bubbled = 0;
            root.addEventListener("click", (ev) => {
                if (ev.type === "click") {
                    bubbled = bubbled + 1;
                }
            });
            child.dispatchEvent("click");

            const box = document.createElement("div");
            box.innerHTML = "<p id='inner-p'>Hello</p>";
            root.appendChild(box);

            Promise.resolve("async-ok").then((val) => {
                if (bubbled === 1) {
                    child.textContent = val;
                }
            });
        "#;
        execute_js_on_dom(script, &mut dom);

        let child_id = dom.get_element_by_id("child-el").unwrap();
        assert_eq!(dom.text_content(child_id), "async-ok");

        let inner_p = dom.get_element_by_id("inner-p").unwrap();
        assert_eq!(dom.text_content(inner_p), "Hello");
    }
}

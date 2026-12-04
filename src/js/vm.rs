use super::bytecode::{Chunk, Env, EnvRef, JsFunction, OpCode, PromiseInner, PromiseState, Value};
use super::gc::GarbageCollector;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

pub type NativeFnHandler = Arc<dyn Fn(&mut VM, &[Value]) -> Value>;

pub struct VM {
    pub stack: Vec<Value>,
    pub globals: HashMap<String, Value>,
    pub env: EnvRef,
    pub native_fns: HashMap<String, NativeFnHandler>,
    pub microtasks: VecDeque<Box<dyn FnOnce(&mut VM)>>,
    pub gc: GarbageCollector,
}

impl VM {
    pub fn new() -> Self {
        let mut vm = VM {
            stack: Vec::new(),
            globals: HashMap::new(),
            env: Env::new(None),
            native_fns: HashMap::new(),
            microtasks: VecDeque::new(),
            gc: GarbageCollector::new(),
        };
        vm.register_builtins();
        vm
    }

    fn register_builtins(&mut self) {
        self.register_native_fn("log", |_vm, args| {
            let output: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            println!("[JS Console] {}", output.join(" "));
            Value::Undefined
        });
        self.globals
            .insert("Promise".to_string(), Value::String("__Promise__".to_string()));
        self.register_native_fn("Promise.resolve", |_vm, args| {
            let val = args.first().cloned().unwrap_or(Value::Undefined);
            Value::Promise(Rc::new(RefCell::new(PromiseInner {
                state: PromiseState::Fulfilled(Box::new(val)),
                then_callbacks: Vec::new(),
            })))
        });
        self.register_native_fn("Promise.reject", |_vm, args| {
            let err = args.first().cloned().unwrap_or(Value::Undefined);
            Value::Promise(Rc::new(RefCell::new(PromiseInner {
                state: PromiseState::Rejected(Box::new(err)),
                then_callbacks: Vec::new(),
            })))
        });
    }

    pub fn is_truthy(val: &Value) -> bool {
        match val {
            Value::Boolean(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::String(s) => !s.is_empty(),
            Value::Null | Value::Undefined => false,
            _ => true,
        }
    }

    pub fn call_function(&mut self, func: &JsFunction, args: &[Value]) -> Value {
        let fn_env = Env::new(func.env.clone().or_else(|| Some(self.env.clone())));
        {
            let mut e = fn_env.borrow_mut();
            for (idx, param) in func.params.iter().enumerate() {
                let val = args.get(idx).cloned().unwrap_or(Value::Undefined);
                e.vars.insert(param.clone(), val);
            }
        }
        let prev_env = self.env.clone();
        self.env = fn_env;
        let stack_base = self.stack.len();
        let res = self.run(&func.chunk);
        self.stack.truncate(stack_base);
        self.env = prev_env;
        res
    }

    pub fn drain_microtasks(&mut self) {
        while let Some(task) = self.microtasks.pop_front() {
            task(self);
        }
    }

    pub fn register_native_fn<F>(&mut self, name: &str, handler: F)
    where
        F: Fn(&mut VM, &[Value]) -> Value + 'static,
    {
        self.globals
            .insert(name.to_string(), Value::NativeFn(name.to_string()));
        self.native_fns.insert(name.to_string(), Arc::new(handler));
    }

    pub fn push(&mut self, val: Value) {
        self.stack.push(val);
    }

    pub fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or(Value::Undefined)
    }

    pub fn run(&mut self, chunk: &Chunk) -> Value {
        let mut ip = 0;
        while ip < chunk.code.len() {
            let op = &chunk.code[ip];
            ip += 1;

            match op {
                OpCode::PushConst(val) => {
                    self.push(val.clone());
                }
                OpCode::Pop => {
                    self.pop();
                }
                OpCode::PushScope => {
                    self.env = Env::new(Some(self.env.clone()));
                }
                OpCode::PopScope => {
                    let parent = self.env.borrow().parent.clone();
                    if let Some(p) = parent {
                        self.env = p;
                    }
                }
                OpCode::DefineVar(name) => {
                    let val = self.pop();
                    if self.env.borrow().parent.is_none() {
                        self.globals.insert(name.clone(), val.clone());
                    }
                    self.env.borrow_mut().vars.insert(name.clone(), val);
                }
                OpCode::GetVar(name) => {
                    let val = self
                        .env
                        .borrow()
                        .get(name)
                        .or_else(|| self.globals.get(name).cloned())
                        .unwrap_or(Value::Undefined);
                    self.push(val);
                }
                OpCode::SetVar(name) => {
                    let val = self.pop();
                    if !self.env.borrow_mut().set_existing(name, val.clone()) {
                        self.globals.insert(name.clone(), val.clone());
                        self.env.borrow_mut().vars.insert(name.clone(), val);
                    } else if self.globals.contains_key(name) {
                        self.globals.insert(name.clone(), val);
                    }
                }
                OpCode::MakeArray(count) => {
                    let mut items = Vec::with_capacity(*count);
                    for _ in 0..*count {
                        items.push(self.pop());
                    }
                    items.reverse();
                    self.push(Value::Array(Rc::new(RefCell::new(items))));
                }
                OpCode::MakeObject(keys) => {
                    let mut vals = Vec::with_capacity(keys.len());
                    for _ in 0..keys.len() {
                        vals.push(self.pop());
                    }
                    vals.reverse();
                    let mut map = HashMap::new();
                    for (k, v) in keys.iter().zip(vals.into_iter()) {
                        map.insert(k.clone(), v);
                    }
                    self.push(Value::Object(Rc::new(RefCell::new(map))));
                }
                OpCode::MakeClosure(func) => {
                    let mut closure = func.clone();
                    closure.env = Some(self.env.clone());
                    self.push(Value::Function(closure));
                }
                OpCode::GetIndex => {
                    let idx_val = self.pop();
                    let obj_val = self.pop();
                    let res = match (&obj_val, &idx_val) {
                        (Value::Array(arr), Value::Number(n)) => {
                            let i = *n as usize;
                            arr.borrow().get(i).cloned().unwrap_or(Value::Undefined)
                        }
                        (Value::NodeList(ids), Value::Number(n)) => {
                            let i = *n as usize;
                            ids.get(i).map(|id| Value::DomNode(*id)).unwrap_or(Value::Undefined)
                        }
                        (Value::Object(map), Value::String(k)) => {
                            map.borrow().get(k).cloned().unwrap_or(Value::Undefined)
                        }
                        (Value::String(s), Value::Number(n)) => {
                            let i = *n as usize;
                            s.chars()
                                .nth(i)
                                .map(|c| Value::String(c.to_string()))
                                .unwrap_or(Value::Undefined)
                        }
                        _ => Value::Undefined,
                    };
                    self.push(res);
                }
                OpCode::SetIndex => {
                    let idx_val = self.pop();
                    let obj_val = self.pop();
                    let val = self.pop();
                    match (&obj_val, &idx_val) {
                        (Value::Array(arr), Value::Number(n)) => {
                            let i = *n as usize;
                            let mut a = arr.borrow_mut();
                            if i < a.len() {
                                a[i] = val;
                            } else if i == a.len() {
                                a.push(val);
                            }
                        }
                        (Value::Object(map), Value::String(k)) => {
                            map.borrow_mut().insert(k.clone(), val);
                        }
                        _ => {}
                    }
                }
                OpCode::GetMember(prop) => {
                    let obj_val = self.pop();
                    let res = match &obj_val {
                        Value::String(s) if s == "__document__" => {
                            Value::NativeFn(format!("document.{}", prop))
                        }
                        Value::String(s) if s == "__window__" => {
                            Value::NativeFn(format!("window.{}", prop))
                        }
                        Value::String(s) if s == "__Promise__" => {
                            Value::NativeFn(format!("Promise.{}", prop))
                        }
                        Value::String(s) if prop == "length" => Value::Number(s.len() as f32),
                        Value::Array(arr) if prop == "length" => {
                            Value::Number(arr.borrow().len() as f32)
                        }
                        Value::Array(_)
                            if matches!(
                                prop.as_str(),
                                "push" | "pop" | "map" | "filter" | "forEach"
                            ) =>
                        {
                            Value::BoundValueMethod {
                                method: format!("array.{}", prop),
                                receiver: Box::new(obj_val.clone()),
                            }
                        }
                        Value::Object(map) => {
                            map.borrow().get(prop).cloned().unwrap_or(Value::Undefined)
                        }
                        Value::Promise(_) if matches!(prop.as_str(), "then" | "catch") => {
                            Value::BoundValueMethod {
                                method: format!("promise.{}", prop),
                                receiver: Box::new(obj_val.clone()),
                            }
                        }
                        Value::NodeList(ids) if prop == "length" => Value::Number(ids.len() as f32),
                        Value::DomNode(id) if prop == "classList" => Value::ClassList(*id),
                        Value::DomNode(id)
                            if matches!(
                                prop.as_str(),
                                "textContent" | "innerHTML" | "id" | "tagName"
                            ) =>
                        {
                            let key = format!("el.get_{}", prop);
                            if let Some(handler) = self.native_fns.get(&key).cloned() {
                                handler(self, &[Value::DomNode(*id)])
                            } else {
                                Value::Undefined
                            }
                        }
                        Value::DomNode(id)
                            if matches!(
                                prop.as_str(),
                                "setAttribute"
                                    | "getAttribute"
                                    | "removeAttribute"
                                    | "addEventListener"
                                    | "dispatchEvent"
                                    | "appendChild"
                                    | "removeChild"
                                    | "insertBefore"
                            ) =>
                        {
                            Value::BoundMethod {
                                method: format!("el.{}", prop),
                                node_id: *id,
                            }
                        }
                        Value::ClassList(id)
                            if matches!(
                                prop.as_str(),
                                "add" | "remove" | "toggle" | "contains"
                            ) =>
                        {
                            Value::BoundMethod {
                                method: format!("classList.{}", prop),
                                node_id: *id,
                            }
                        }
                        Value::MediaQueryList { matches, .. } if prop == "matches" => {
                            Value::Boolean(*matches)
                        }
                        Value::MediaQueryList { media, .. } if prop == "media" => {
                            Value::String(media.clone())
                        }
                        _ => Value::Undefined,
                    };
                    self.push(res);
                }
                OpCode::SetMember(prop) => {
                    let obj = self.pop();
                    let val = self.pop();
                    match obj {
                        Value::Object(map) => {
                            map.borrow_mut().insert(prop.clone(), val);
                        }
                        Value::DomNode(id) => {
                            let key = format!("el.set_{}", prop);
                            if let Some(handler) = self.native_fns.get(&key).cloned() {
                                handler(self, &[Value::DomNode(id), val]);
                            }
                        }
                        _ => {}
                    }
                }
                OpCode::Not => {
                    let v = self.pop();
                    self.push(Value::Boolean(!Self::is_truthy(&v)));
                }
                OpCode::Neg => {
                    let v = self.pop();
                    match v {
                        Value::Number(n) => self.push(Value::Number(-n)),
                        _ => self.push(Value::Undefined),
                    }
                }
                OpCode::Add => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => self.push(Value::Number(n1 + n2)),
                        (Value::String(s1), Value::String(s2)) => {
                            self.push(Value::String(format!("{}{}", s1, s2)))
                        }
                        (Value::String(s1), Value::Number(n2)) => {
                            self.push(Value::String(format!("{}{}", s1, n2)))
                        }
                        (Value::Number(n1), Value::String(s2)) => {
                            self.push(Value::String(format!("{}{}", n1, s2)))
                        }
                        _ => self.push(Value::Undefined),
                    }
                }
                OpCode::Sub => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => self.push(Value::Number(n1 - n2)),
                        _ => self.push(Value::Undefined),
                    }
                }
                OpCode::Mul => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => self.push(Value::Number(n1 * n2)),
                        _ => self.push(Value::Undefined),
                    }
                }
                OpCode::Div => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => self.push(Value::Number(n1 / n2)),
                        _ => self.push(Value::Undefined),
                    }
                }
                OpCode::Mod => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => self.push(Value::Number(n1 % n2)),
                        _ => self.push(Value::Undefined),
                    }
                }
                OpCode::Equal => {
                    let b = self.pop();
                    let a = self.pop();
                    self.push(Value::Boolean(a == b));
                }
                OpCode::NotEqual => {
                    let b = self.pop();
                    let a = self.pop();
                    self.push(Value::Boolean(a != b));
                }
                OpCode::LessThan => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => {
                            self.push(Value::Boolean(n1 < n2))
                        }
                        _ => self.push(Value::Boolean(false)),
                    }
                }
                OpCode::LessEqual => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => {
                            self.push(Value::Boolean(n1 <= n2))
                        }
                        _ => self.push(Value::Boolean(false)),
                    }
                }
                OpCode::GreaterThan => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => {
                            self.push(Value::Boolean(n1 > n2))
                        }
                        _ => self.push(Value::Boolean(false)),
                    }
                }
                OpCode::GreaterEqual => {
                    let b = self.pop();
                    let a = self.pop();
                    match (a, b) {
                        (Value::Number(n1), Value::Number(n2)) => {
                            self.push(Value::Boolean(n1 >= n2))
                        }
                        _ => self.push(Value::Boolean(false)),
                    }
                }
                OpCode::Jump(target) => {
                    ip = *target;
                }
                OpCode::JumpIfFalse(target) => {
                    let cond = self.pop();
                    if !Self::is_truthy(&cond) {
                        ip = *target;
                    }
                }
                OpCode::JumpIfTrue(target) => {
                    let cond = self.pop();
                    if Self::is_truthy(&cond) {
                        ip = *target;
                    }
                }
                OpCode::Call(arg_count) => {
                    let callee = self.pop();
                    let mut args = Vec::new();
                    for _ in 0..*arg_count {
                        args.push(self.pop());
                    }
                    args.reverse();

                    match callee {
                        Value::NativeFn(name) => {
                            if let Some(handler) = self.native_fns.get(&name).cloned() {
                                let res = handler(self, &args);
                                self.push(res);
                            } else {
                                self.push(Value::Undefined);
                            }
                        }
                        Value::Function(func) => {
                            let res = self.call_function(&func, &args);
                            self.push(res);
                        }
                        Value::BoundMethod { method, node_id } => {
                            if let Some(handler) = self.native_fns.get(&method).cloned() {
                                let mut full_args = Vec::with_capacity(args.len() + 1);
                                full_args.push(Value::DomNode(node_id));
                                full_args.extend(args);
                                let res = handler(self, &full_args);
                                self.push(res);
                            } else {
                                self.push(Value::Undefined);
                            }
                        }
                        Value::BoundValueMethod { method, receiver } => {
                            let res = self.call_value_method(&method, *receiver, &args);
                            self.push(res);
                        }
                        _ => {
                            self.push(Value::Undefined);
                        }
                    }
                }
                OpCode::Return => {
                    let val = self.pop();
                    return val;
                }
            }
        }
        self.stack.last().cloned().unwrap_or(Value::Undefined)
    }

    fn call_value_method(&mut self, method: &str, receiver: Value, args: &[Value]) -> Value {
        match (method, receiver) {
            ("array.push", Value::Array(arr)) => {
                let mut a = arr.borrow_mut();
                for arg in args {
                    a.push(arg.clone());
                }
                Value::Number(a.len() as f32)
            }
            ("array.pop", Value::Array(arr)) => arr.borrow_mut().pop().unwrap_or(Value::Undefined),
            ("array.forEach", Value::Array(arr)) => {
                if let Some(Value::Function(cb)) = args.first() {
                    let items = arr.borrow().clone();
                    for (idx, item) in items.into_iter().enumerate() {
                        self.call_function(cb, &[item, Value::Number(idx as f32)]);
                    }
                }
                Value::Undefined
            }
            ("array.map", Value::Array(arr)) => {
                let mut out = Vec::new();
                if let Some(Value::Function(cb)) = args.first() {
                    let items = arr.borrow().clone();
                    for (idx, item) in items.into_iter().enumerate() {
                        out.push(self.call_function(cb, &[item, Value::Number(idx as f32)]));
                    }
                }
                Value::Array(Rc::new(RefCell::new(out)))
            }
            ("array.filter", Value::Array(arr)) => {
                let mut out = Vec::new();
                if let Some(Value::Function(cb)) = args.first() {
                    let items = arr.borrow().clone();
                    for (idx, item) in items.into_iter().enumerate() {
                        let keep = self.call_function(cb, &[item.clone(), Value::Number(idx as f32)]);
                        if Self::is_truthy(&keep) {
                            out.push(item);
                        }
                    }
                }
                Value::Array(Rc::new(RefCell::new(out)))
            }
            ("promise.then", Value::Promise(p)) => {
                let next = Rc::new(RefCell::new(PromiseInner {
                    state: PromiseState::Pending,
                    then_callbacks: Vec::new(),
                }));
                let on_fulfilled = match args.first() {
                    Some(Value::Function(f)) => Some(f.clone()),
                    _ => None,
                };
                let state_snapshot = p.borrow().state.clone();
                match state_snapshot {
                    PromiseState::Fulfilled(val) => {
                        let next_clone = next.clone();
                        let val_inner = *val;
                        self.microtasks.push_back(Box::new(move |vm| {
                            let out = if let Some(cb) = on_fulfilled {
                                vm.call_function(&cb, &[val_inner])
                            } else {
                                val_inner
                            };
                            next_clone.borrow_mut().state = PromiseState::Fulfilled(Box::new(out));
                        }));
                    }
                    PromiseState::Rejected(err) => {
                        next.borrow_mut().state = PromiseState::Rejected(err);
                    }
                    PromiseState::Pending => {
                        p.borrow_mut()
                            .then_callbacks
                            .push((on_fulfilled, None, next.clone()));
                    }
                }
                Value::Promise(next)
            }
            ("promise.catch", Value::Promise(p)) => {
                let next = Rc::new(RefCell::new(PromiseInner {
                    state: PromiseState::Pending,
                    then_callbacks: Vec::new(),
                }));
                let on_rejected = match args.first() {
                    Some(Value::Function(f)) => Some(f.clone()),
                    _ => None,
                };
                let state_snapshot = p.borrow().state.clone();
                match state_snapshot {
                    PromiseState::Rejected(err) => {
                        let next_clone = next.clone();
                        let err_inner = *err;
                        self.microtasks.push_back(Box::new(move |vm| {
                            let out = if let Some(cb) = on_rejected {
                                vm.call_function(&cb, &[err_inner])
                            } else {
                                err_inner
                            };
                            next_clone.borrow_mut().state = PromiseState::Fulfilled(Box::new(out));
                        }));
                    }
                    PromiseState::Fulfilled(val) => {
                        next.borrow_mut().state = PromiseState::Fulfilled(val);
                    }
                    PromiseState::Pending => {
                        p.borrow_mut()
                            .then_callbacks
                            .push((None, on_rejected, next.clone()));
                    }
                }
                Value::Promise(next)
            }
            _ => Value::Undefined,
        }
    }
}

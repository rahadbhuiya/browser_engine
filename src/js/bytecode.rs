use super::ast::{BinaryOp, Expr, Literal, Program, Stmt, UnaryOp};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub type EnvRef = Rc<RefCell<Env>>;

#[derive(Debug, Clone)]
pub struct Env {
    pub vars: HashMap<String, Value>,
    pub parent: Option<EnvRef>,
}

impl Env {
    pub fn new(parent: Option<EnvRef>) -> EnvRef {
        Rc::new(RefCell::new(Env {
            vars: HashMap::new(),
            parent,
        }))
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(v) = self.vars.get(name) {
            return Some(v.clone());
        }
        if let Some(ref p) = self.parent {
            return p.borrow().get(name);
        }
        None
    }

    pub fn set_existing(&mut self, name: &str, val: Value) -> bool {
        if self.vars.contains_key(name) {
            self.vars.insert(name.to_string(), val);
            return true;
        }
        if let Some(ref p) = self.parent {
            return p.borrow_mut().set_existing(name, val);
        }
        false
    }
}

#[derive(Debug, Clone)]
pub struct JsFunction {
    pub name: Option<String>,
    pub params: Vec<String>,
    pub chunk: Chunk,
    pub env: Option<EnvRef>,
}

impl PartialEq for JsFunction {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.params == other.params && self.chunk.code == other.chunk.code
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PromiseState {
    Pending,
    Fulfilled(Box<Value>),
    Rejected(Box<Value>),
}

#[derive(Debug, Clone)]
pub struct PromiseInner {
    pub state: PromiseState,
    pub then_callbacks: Vec<(Option<JsFunction>, Option<JsFunction>, Rc<RefCell<PromiseInner>>)>,
}

#[derive(Debug, Clone)]
pub enum Value {
    Undefined,
    Null,
    Boolean(bool),
    Number(f32),
    String(String),
    NativeFn(String),
    Function(JsFunction),
    Array(Rc<RefCell<Vec<Value>>>),
    Object(Rc<RefCell<HashMap<String, Value>>>),
    Promise(Rc<RefCell<PromiseInner>>),
    DomNode(usize),
    NodeList(Vec<usize>),
    ClassList(usize),
    BoundMethod { method: String, node_id: usize },
    BoundValueMethod { method: String, receiver: Box<Value> },
    MediaQueryList { matches: bool, media: String },
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Boolean(a), Value::Boolean(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::NativeFn(a), Value::NativeFn(b)) => a == b,
            (Value::Function(a), Value::Function(b)) => a == b,
            (Value::Array(a), Value::Array(b)) => Rc::ptr_eq(a, b),
            (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
            (Value::Promise(a), Value::Promise(b)) => Rc::ptr_eq(a, b),
            (Value::DomNode(a), Value::DomNode(b)) => a == b,
            (Value::NodeList(a), Value::NodeList(b)) => a == b,
            (Value::ClassList(a), Value::ClassList(b)) => a == b,
            (
                Value::BoundMethod { method: m1, node_id: n1 },
                Value::BoundMethod { method: m2, node_id: n2 },
            ) => m1 == m2 && n1 == n2,
            (
                Value::MediaQueryList { matches: a, media: m1 },
                Value::MediaQueryList { matches: b, media: m2 },
            ) => a == b && m1 == m2,
            _ => false,
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Undefined => write!(f, "undefined"),
            Value::Null => write!(f, "null"),
            Value::Boolean(b) => write!(f, "{}", b),
            Value::Number(n) => write!(f, "{}", n),
            Value::String(s) => write!(f, "{}", s),
            Value::NativeFn(name) => write!(f, "[native function {}]", name),
            Value::Function(func) => {
                write!(f, "[function {}]", func.name.as_deref().unwrap_or("anonymous"))
            }
            Value::Array(arr) => write!(f, "[Array({})]", arr.borrow().len()),
            Value::Object(_) => write!(f, "[object Object]"),
            Value::Promise(_) => write!(f, "[object Promise]"),
            Value::DomNode(id) => write!(f, "[Element #{}]", id),
            Value::NodeList(ids) => write!(f, "[NodeList({})]", ids.len()),
            Value::ClassList(id) => write!(f, "[DOMTokenList #{}]", id),
            Value::BoundMethod { method, .. } => write!(f, "[native method {}]", method),
            Value::BoundValueMethod { method, .. } => write!(f, "[native method {}]", method),
            Value::MediaQueryList { matches, media } => {
                write!(f, "MediaQueryList(media={}, matches={})", media, matches)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OpCode {
    PushConst(Value),
    Pop,
    DefineVar(String),
    GetVar(String),
    SetVar(String),
    GetMember(String),
    SetMember(String),
    GetIndex,
    SetIndex,
    MakeArray(usize),
    MakeObject(Vec<String>),
    MakeClosure(JsFunction),
    PushScope,
    PopScope,
    Not,
    Neg,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Equal,
    NotEqual,
    LessThan,
    LessEqual,
    GreaterThan,
    GreaterEqual,
    Jump(usize),
    JumpIfFalse(usize),
    JumpIfTrue(usize),
    Call(usize), // arg_count
    Return,
}

#[derive(Debug, Clone, Default)]
pub struct Chunk {
    pub code: Vec<OpCode>,
}

impl Chunk {
    pub fn emit(&mut self, op: OpCode) -> usize {
        self.code.push(op);
        self.code.len() - 1
    }
}

pub struct Compiler {
    chunk: Chunk,
}

impl Compiler {
    pub fn new() -> Self {
        Compiler {
            chunk: Chunk::default(),
        }
    }

    pub fn compile(mut self, program: &Program) -> Chunk {
        for stmt in &program.body {
            self.compile_stmt(stmt);
        }
        self.chunk
    }

    fn compile_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::VarDecl { name, initializer } => {
                if let Some(init) = initializer {
                    self.compile_expr(init);
                } else {
                    self.chunk.emit(OpCode::PushConst(Value::Undefined));
                }
                self.chunk.emit(OpCode::DefineVar(name.clone()));
            }
            Stmt::Expr(expr) => {
                self.compile_expr(expr);
                self.chunk.emit(OpCode::Pop);
            }
            Stmt::Block(stmts) => {
                self.chunk.emit(OpCode::PushScope);
                for s in stmts {
                    self.compile_stmt(s);
                }
                self.chunk.emit(OpCode::PopScope);
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.compile_expr(condition);
                let jump_false_idx = self.chunk.emit(OpCode::JumpIfFalse(0));
                self.compile_stmt(then_branch);

                if let Some(else_stmt) = else_branch {
                    let jump_end_idx = self.chunk.emit(OpCode::Jump(0));
                    let else_start = self.chunk.code.len();
                    self.chunk.code[jump_false_idx] = OpCode::JumpIfFalse(else_start);
                    self.compile_stmt(else_stmt);
                    let end = self.chunk.code.len();
                    self.chunk.code[jump_end_idx] = OpCode::Jump(end);
                } else {
                    let else_start = self.chunk.code.len();
                    self.chunk.code[jump_false_idx] = OpCode::JumpIfFalse(else_start);
                }
            }
            Stmt::While { condition, body } => {
                let loop_start = self.chunk.code.len();
                self.compile_expr(condition);
                let jump_false_idx = self.chunk.emit(OpCode::JumpIfFalse(0));
                self.compile_stmt(body);
                self.chunk.emit(OpCode::Jump(loop_start));
                let loop_end = self.chunk.code.len();
                self.chunk.code[jump_false_idx] = OpCode::JumpIfFalse(loop_end);
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
            } => {
                self.chunk.emit(OpCode::PushScope);
                if let Some(init_stmt) = init {
                    self.compile_stmt(init_stmt);
                }
                let loop_start = self.chunk.code.len();
                let jump_false_idx = if let Some(cond) = condition {
                    self.compile_expr(cond);
                    Some(self.chunk.emit(OpCode::JumpIfFalse(0)))
                } else {
                    None
                };
                self.compile_stmt(body);
                if let Some(upd) = update {
                    self.compile_expr(upd);
                    self.chunk.emit(OpCode::Pop);
                }
                self.chunk.emit(OpCode::Jump(loop_start));
                let loop_end = self.chunk.code.len();
                if let Some(idx) = jump_false_idx {
                    self.chunk.code[idx] = OpCode::JumpIfFalse(loop_end);
                }
                self.chunk.emit(OpCode::PopScope);
            }
            Stmt::FunctionDecl { name, params, body } => {
                let mut fn_compiler = Compiler::new();
                for s in body {
                    fn_compiler.compile_stmt(s);
                }
                let func = JsFunction {
                    name: Some(name.clone()),
                    params: params.clone(),
                    chunk: fn_compiler.chunk,
                    env: None,
                };
                self.chunk.emit(OpCode::MakeClosure(func));
                self.chunk.emit(OpCode::DefineVar(name.clone()));
            }
            Stmt::Return(expr) => {
                if let Some(e) = expr {
                    self.compile_expr(e);
                } else {
                    self.chunk.emit(OpCode::PushConst(Value::Undefined));
                }
                self.chunk.emit(OpCode::Return);
            }
        }
    }

    fn compile_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Literal(lit) => {
                let val = match lit {
                    Literal::Number(n) => Value::Number(*n),
                    Literal::String(s) => Value::String(s.clone()),
                    Literal::Boolean(b) => Value::Boolean(*b),
                    Literal::Null => Value::Null,
                    Literal::Undefined => Value::Undefined,
                };
                self.chunk.emit(OpCode::PushConst(val));
            }
            Expr::Identifier(name) => {
                self.chunk.emit(OpCode::GetVar(name.clone()));
            }
            Expr::Unary { op, expr } => {
                self.compile_expr(expr);
                match op {
                    UnaryOp::Not => self.chunk.emit(OpCode::Not),
                    UnaryOp::Neg => self.chunk.emit(OpCode::Neg),
                };
            }
            Expr::Binary { op, left, right } => {
                match op {
                    BinaryOp::And => {
                        self.compile_expr(left);
                        let j = self.chunk.emit(OpCode::JumpIfFalse(0));
                        self.compile_expr(right);
                        let end = self.chunk.emit(OpCode::Jump(0));
                        let f_idx = self.chunk.code.len();
                        self.chunk.code[j] = OpCode::JumpIfFalse(f_idx);
                        self.chunk.emit(OpCode::PushConst(Value::Boolean(false)));
                        let end_idx = self.chunk.code.len();
                        self.chunk.code[end] = OpCode::Jump(end_idx);
                    }
                    BinaryOp::Or => {
                        self.compile_expr(left);
                        let j = self.chunk.emit(OpCode::JumpIfTrue(0));
                        self.compile_expr(right);
                        let end = self.chunk.emit(OpCode::Jump(0));
                        let t_idx = self.chunk.code.len();
                        self.chunk.code[j] = OpCode::JumpIfTrue(t_idx);
                        self.chunk.emit(OpCode::PushConst(Value::Boolean(true)));
                        let end_idx = self.chunk.code.len();
                        self.chunk.code[end] = OpCode::Jump(end_idx);
                    }
                    _ => {
                        self.compile_expr(left);
                        self.compile_expr(right);
                        match op {
                            BinaryOp::Add => self.chunk.emit(OpCode::Add),
                            BinaryOp::Sub => self.chunk.emit(OpCode::Sub),
                            BinaryOp::Mul => self.chunk.emit(OpCode::Mul),
                            BinaryOp::Div => self.chunk.emit(OpCode::Div),
                            BinaryOp::Mod => self.chunk.emit(OpCode::Mod),
                            BinaryOp::Equal | BinaryOp::StrictEqual => {
                                self.chunk.emit(OpCode::Equal)
                            }
                            BinaryOp::NotEqual | BinaryOp::StrictNotEqual => {
                                self.chunk.emit(OpCode::NotEqual)
                            }
                            BinaryOp::LessThan => self.chunk.emit(OpCode::LessThan),
                            BinaryOp::LessEqual => self.chunk.emit(OpCode::LessEqual),
                            BinaryOp::GreaterThan => self.chunk.emit(OpCode::GreaterThan),
                            BinaryOp::GreaterEqual => self.chunk.emit(OpCode::GreaterEqual),
                            BinaryOp::And | BinaryOp::Or => unreachable!(),
                        };
                    }
                }
            }
            Expr::Assign { target, value } => {
                self.compile_expr(value);
                match &**target {
                    Expr::Identifier(name) => {
                        self.chunk.emit(OpCode::SetVar(name.clone()));
                    }
                    Expr::Member { object, property } => {
                        self.compile_expr(object);
                        self.chunk.emit(OpCode::SetMember(property.clone()));
                    }
                    Expr::Index { object, index } => {
                        self.compile_expr(object);
                        self.compile_expr(index);
                        self.chunk.emit(OpCode::SetIndex);
                    }
                    _ => {}
                }
            }
            Expr::Member { object, property } => {
                self.compile_expr(object);
                self.chunk.emit(OpCode::GetMember(property.clone()));
            }
            Expr::Index { object, index } => {
                self.compile_expr(object);
                self.compile_expr(index);
                self.chunk.emit(OpCode::GetIndex);
            }
            Expr::Array(items) => {
                for item in items {
                    self.compile_expr(item);
                }
                self.chunk.emit(OpCode::MakeArray(items.len()));
            }
            Expr::Object(props) => {
                let mut keys = Vec::with_capacity(props.len());
                for (k, v) in props {
                    keys.push(k.clone());
                    self.compile_expr(v);
                }
                self.chunk.emit(OpCode::MakeObject(keys));
            }
            Expr::Function { params, body } => {
                let mut fn_compiler = Compiler::new();
                for s in body {
                    fn_compiler.compile_stmt(s);
                }
                let func = JsFunction {
                    name: None,
                    params: params.clone(),
                    chunk: fn_compiler.chunk,
                    env: None,
                };
                self.chunk.emit(OpCode::MakeClosure(func));
            }
            Expr::Call { callee, args } => {
                for arg in args {
                    self.compile_expr(arg);
                }
                self.compile_expr(callee);
                self.chunk.emit(OpCode::Call(args.len()));
            }
        }
    }
}

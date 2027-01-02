//! Rust-native compat layer (PyO3 embedded CPython).
//!
//! The compat surface Python modules import (`loader.Module`,
//! `@loader.command`, config, db, inline, security, utils) is
//! defined here as Rust classes/functions and registered into
//! `sys.modules` under every framework's import paths (MCUB
//! `core.lib.loader.*`, Hikka/Heroku/FTG `..loader`,
//! Ataraxia). Python remains only the interpreter executing the
//! module's own code; the compat implementation is Rust.
//!
//! Gated behind the `rust-compat` Cargo feature and the
//! `RCUB_RUST_COMPAT=1` environment flag. The Python sidecar in
//! `pymodules.rs` stays the default path until this layer is
//! proven on device; nothing here replaces it yet.

use pyo3::exceptions::{
    PyAttributeError, PyImportError, PyKeyError, PyNotImplementedError,
    PyStopIteration, PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString, PyTuple, PyType};
use std::collections::HashSet;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub fn enabled() -> bool {
    std::env::var("RCUB_RUST_COMPAT").as_deref() == Ok("1")
}

/// Synchronous bridge to the kernel ActionHandler (grammers).
/// pymodules installs it before embedded dispatch; ClientProxy
/// methods call it with the same action JSON the sidecar sends
/// ({"kind":"send_message",...}) and get the same JSON result.
pub type SyncActionHandler = Arc<
    dyn Fn(serde_json::Value) -> Result<serde_json::Value, String>
        + Send
        + Sync,
>;

static ACTION_HANDLER: Mutex<Option<SyncActionHandler>> =
    Mutex::new(None);

pub fn set_action_handler(handler: Option<SyncActionHandler>) {
    *ACTION_HANDLER.lock().unwrap() = handler;
}

pub fn has_action_handler() -> bool {
    ACTION_HANDLER.lock().unwrap().is_some()
}

fn rpc(action: serde_json::Value) -> Result<serde_json::Value, String> {
    let handler = ACTION_HANDLER
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| {
            "RCUB_NO_CLIENT: no Telegram client wired".to_string()
        })?;
    handler(action)
}

fn rpc_py_to_json(value: &Bound<'_, PyAny>) -> serde_json::Value {
    if value.is_none() {
        return serde_json::Value::Null;
    }
    if let Ok(v) = value.extract::<bool>() {
        return serde_json::json!(v);
    }
    if let Ok(v) = value.extract::<i64>() {
        return serde_json::json!(v);
    }
    if let Ok(v) = value.extract::<f64>() {
        return serde_json::json!(v);
    }
    if let Ok(v) = value.extract::<String>() {
        return serde_json::json!(v);
    }
    if let Ok(bytes) = value.extract::<Vec<u8>>() {
        use std::fmt::Write as _;
        let mut hex = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(hex, "{b:02x}");
        }
        return serde_json::json!({"__bytes_hex__": hex});
    }
    if let Ok(list) = value.cast::<PyList>() {
        return serde_json::Value::Array(
            list.iter().map(|item| rpc_py_to_json(&item)).collect(),
        );
    }
    if let Ok(tuple) = value.cast::<PyTuple>() {
        return serde_json::Value::Array(
            tuple.iter().map(|item| rpc_py_to_json(&item)).collect(),
        );
    }
    if let Ok(dict) = value.cast::<PyDict>() {
        let mut out = serde_json::Map::new();
        for (key, item) in dict.iter() {
            let key = key
                .extract::<String>()
                .unwrap_or_else(|_| key.to_string());
            out.insert(key, rpc_py_to_json(&item));
        }
        return serde_json::Value::Object(out);
    }
    // Entity/message proxies and TL objects: id/chat_id attrs.
    for attr in ["chat_id", "id", "user_id", "channel_id"] {
        if let Ok(v) = value.getattr(attr) {
            if let Ok(id) = v.extract::<i64>() {
                if id != 0 {
                    return serde_json::json!(id);
                }
            }
        }
    }
    if let Ok(path) = value.getattr("name") {
        if let Ok(name) = path.extract::<String>() {
            return serde_json::json!(name);
        }
    }
    serde_json::json!(value.to_string())
}

fn rpc_json_to_py(
    py: Python<'_>,
    value: &serde_json::Value,
) -> PyResult<Py<PyAny>> {
    Ok(match value {
        serde_json::Value::Null => py.None(),
        serde_json::Value::Bool(v) => {
            v.into_pyobject(py)?.to_owned().into_any().unbind()
        }
        serde_json::Value::Number(v) => {
            if let Some(i) = v.as_i64() {
                i.into_pyobject(py)?.to_owned().into_any().unbind()
            } else {
                v.as_f64()
                    .unwrap_or_default()
                    .into_pyobject(py)?
                    .to_owned()
                    .into_any()
                    .unbind()
            }
        }
        serde_json::Value::String(v) => {
            v.clone().into_pyobject(py)?.into_any().unbind()
        }
        serde_json::Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(rpc_json_to_py(py, item)?.bind(py))?;
            }
            list.into_any().unbind()
        }
        serde_json::Value::Object(map) => {
            // Entity/message dicts become attribute objects like
            // the sidecar Entity/Message wrappers, keeping dict
            // access through __dict__.
            let types = PyModule::import(py, "types")?;
            let ns = types.getattr("SimpleNamespace")?.call0()?;
            for (key, item) in map {
                let converted = rpc_json_to_py(py, item)?;
                let _ = ns.setattr(key.as_str(), converted.bind(py));
            }
            ns.unbind()
        }
    })
}

/// Build an action object from a client method call, mirroring
/// the sidecar _rpc shapes.
fn build_action(
    kind: &str,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> serde_json::Value {
    let mut action = serde_json::Map::new();
    action.insert("kind".into(), serde_json::json!(kind));
    let positional: &[&str] = match kind {
        "send_message" | "send_rich_message" => &["chat_id", "text"],
        "edit_message" | "edit_rich_message" => {
            &["chat_id", "message_id", "text"]
        }
        "send_file" => &["chat_id", "file"],
        "delete_messages" => &["chat_id", "message_ids"],
        "get_entity" | "get_messages" | "get_participants"
        | "iter_messages" | "iter_participants" => &["chat_id"],
        "download_media" | "download_profile_photo" => {
            &["message_id", "file"]
        }
        "pin_message" | "unpin_message" => &["chat_id", "message_id"],
        "forward_messages" => &["chat_id", "message_ids", "from_chat_id"],
        "send_reaction" => &["chat_id", "message_id", "reaction"],
        "kick_participant" | "edit_permissions" | "edit_admin" => {
            &["chat_id", "user_id"]
        }
        "raw" => &["request"],
        _ => &["chat_id", "text"],
    };
    for (index, arg) in args.iter().enumerate() {
        let key = positional
            .get(index)
            .map(|k| k.to_string())
            .unwrap_or_else(|| format!("arg{index}"));
        let mut value = rpc_py_to_json(&arg);
        // Entity objects arrive as ids; text position stays text.
        if key == "text" && !value.is_string() {
            value = serde_json::json!(arg.to_string());
        }
        action.insert(key, value);
    }
    if let Some(kwargs) = kwargs {
        for (key, value) in kwargs.iter() {
            if let Ok(key) = key.extract::<String>() {
                action.insert(key, rpc_py_to_json(&value));
            }
        }
    }
    serde_json::Value::Object(action)
}

fn rpc_awaitable(
    py: Python<'_>,
    kind: &str,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let action = build_action(kind, args, kwargs);
    match rpc(action) {
        Ok(result) => {
            let value = rpc_json_to_py(py, &result)?;
            Ok(AwaitableValue::new(py, value.bind(py).clone())?
                .into_any())
        }
        Err(e) => Err(PyValueError::new_err(e)),
    }
}

/// Generic client method: any attribute access on ClientProxy
/// becomes an RPC call of the same kind, like the sidecar
/// client surface.
#[pyclass(module = "rcub_rust_compat")]
pub struct ClientMethod {
    pub kind: String,
}

#[pymethods]
impl ClientMethod {
    #[pyo3(signature = (*args, **kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        rpc_awaitable(py, &self.kind, args, kwargs)
    }
}

/// Register the Rust compat modules into the embedded interpreter.
/// Safe to call once at startup when the feature + flag are on.
pub fn init() -> Result<(), String> {
    Python::attach(|py| {
        register_modules(py).map_err(|e| format!("rust_compat init: {e}"))
    })
}

// ---------------------------------------------------------------------------
// Awaitable wrapper: Rust methods that module code `await`s.
// ---------------------------------------------------------------------------

#[pyclass(module = "rcub_rust_compat")]
pub struct AwaitableValue {
    value: Py<PyAny>,
    done: bool,
}

impl AwaitableValue {
    fn new(py: Python<'_>, value: Bound<'_, PyAny>) -> PyResult<Py<Self>> {
        Py::new(
            py,
            Self {
                value: value.unbind(),
                done: false,
            },
        )
    }
    fn none(py: Python<'_>) -> PyResult<Py<Self>> {
        Self::new(py, py.None().bind(py).clone())
    }
}

#[pymethods]
impl AwaitableValue {
    fn __await__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    fn __next__(mut slf: PyRefMut<'_, Self>) -> PyResult<Py<PyAny>> {
        if slf.done {
            return Err(PyStopIteration::new_err(()));
        }
        slf.done = true;
        let value = slf.value.clone_ref(slf.py());
        Err(PyStopIteration::new_err(value))
    }
}

fn ensure_awaitable(py: Python<'_>, value: Py<PyAny>) -> PyResult<Py<PyAny>> {
    let bound = value.bind(py);
    if bound.hasattr("__await__")? {
        Ok(value)
    } else {
        Ok(AwaitableValue::new(py, bound.clone())?.into_any())
    }
}

// ---------------------------------------------------------------------------
// Config: ConfigValue / ModuleConfig / validators
// ---------------------------------------------------------------------------

#[pyclass(module = "rcub_rust_compat")]
pub struct ConfigValue {
    #[pyo3(get)]
    pub option: String,
    pub default: Py<PyAny>,
    pub doc: Py<PyAny>,
    pub validator: Option<Py<PyAny>>,
}

#[pymethods]
impl ConfigValue {
    #[new]
    #[pyo3(signature = (option=None, default=None, doc=None, validator=None, description=None))]
    fn new(
        py: Python<'_>,
        option: Option<Py<PyAny>>,
        default: Option<Py<PyAny>>,
        doc: Option<Py<PyAny>>,
        validator: Option<Py<PyAny>>,
        description: Option<Py<PyAny>>,
    ) -> Self {
        let doc = doc.or(description);
        // Ethene Option(default, doc, validator): first arg is
        // the default value, option name comes from the class
        // attribute it is assigned to.
        let first_is_name = option
            .as_ref()
            .map(|o| o.bind(py).is_instance_of::<pyo3::types::PyString>())
            .unwrap_or(false);
        if first_is_name {
            Self {
                option: option
                    .and_then(|o| o.bind(py).extract::<String>().ok())
                    .unwrap_or_default(),
                default: default.unwrap_or_else(|| py.None()),
                doc: doc.unwrap_or_else(|| py.None()),
                validator,
            }
        } else {
            Self {
                option: String::new(),
                default: option.unwrap_or_else(|| py.None()),
                doc: default.unwrap_or_else(|| py.None()),
                validator: doc.or(validator),
            }
        }
    }
    #[getter]
    fn default(&self, py: Python<'_>) -> Py<PyAny> {
        self.default.clone_ref(py)
    }
    #[getter]
    fn doc(&self, py: Python<'_>) -> Py<PyAny> {
        if let Ok(text) = self.doc.bind(py).call0() {
            return text.unbind();
        }
        self.doc.clone_ref(py)
    }
}

macro_rules! validator_class {
    ($name:ident, $pyname:literal, $check:expr) => {
        #[pyclass(module = "rcub_rust_compat", name = $pyname)]
        pub struct $name {
            args: Vec<Py<PyAny>>,
        }
        #[pymethods]
        impl $name {
            #[new]
            #[pyo3(signature = (*args, **_kwargs))]
            fn new(
                args: &Bound<'_, PyTuple>,
                _kwargs: Option<&Bound<'_, PyDict>>,
            ) -> Self {
                Self {
                    args: args.iter().map(|a| a.unbind()).collect(),
                }
            }
            fn validate<'py>(&self, py: Python<'py>, value: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
                let check: fn(&Self, Python<'_>, &Bound<'_, PyAny>) -> PyResult<()> =
                    $check;
                check(self, py, &value)?;
                Ok(value)
            }
            fn __call__<'py>(&self, py: Python<'py>, value: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
                self.validate(py, value)
            }
        }
    };
}

validator_class!(Boolean, "Boolean", |_, _, v| {
    if v.is_instance_of::<pyo3::types::PyBool>() || v.is_none() {
        Ok(())
    } else {
        Err(PyValueError::new_err("expected boolean"))
    }
});
validator_class!(ValidatorString, "String", |_, _, v| {
    if v.is_instance_of::<pyo3::types::PyString>() || v.is_none() {
        Ok(())
    } else {
        Err(PyValueError::new_err("expected string"))
    }
});
validator_class!(Secret, "Secret", |_, _, v| {
    if v.is_instance_of::<pyo3::types::PyString>() || v.is_none() {
        Ok(())
    } else {
        Err(PyValueError::new_err("expected string"))
    }
});
validator_class!(Link, "Link", |_, _, v| {
    if v.is_instance_of::<pyo3::types::PyString>() || v.is_none() {
        Ok(())
    } else {
        Err(PyValueError::new_err("expected link string"))
    }
});
validator_class!(Integer, "Integer", |_, _, v| {
    if v.is_instance_of::<pyo3::types::PyInt>() || v.is_none() {
        Ok(())
    } else {
        Err(PyValueError::new_err("expected integer"))
    }
});
validator_class!(Float, "Float", |_, _, v| {
    if v.is_instance_of::<pyo3::types::PyFloat>()
        || v.is_instance_of::<pyo3::types::PyInt>()
        || v.is_none()
    {
        Ok(())
    } else {
        Err(PyValueError::new_err("expected float"))
    }
});
validator_class!(Choice, "Choice", |slf, py, v| {
    if let Some(choices) = slf.args.first() {
        let choices = choices.bind(py);
        if let Ok(iter) = choices.try_iter() {
            for item in iter {
                if item?.eq(v)? {
                    return Ok(());
                }
            }
            return Err(PyValueError::new_err("value not in choices"));
        }
    }
    Ok(())
});
validator_class!(Series, "Series", |_, _, _| Ok(()));
validator_class!(Validator, "Validator", |_, _, _| Ok(()));
validator_class!(Placeholders, "Placeholders", |_, _, _| Ok(()));
validator_class!(Emoji, "Emoji", |_, _, _| Ok(()));
validator_class!(NoneType, "NoneType", |_, _, _| Ok(()));
validator_class!(EntityLike, "EntityLike", |_, _, _| Ok(()));
validator_class!(TelegramID, "TelegramID", |_, _, _| Ok(()));
validator_class!(Hidden, "Hidden", |_, _, _| Ok(()));
validator_class!(RegExp, "RegExp", |_, _, _| Ok(()));
validator_class!(Union, "Union", |_, _, _| Ok(()));
validator_class!(MultiChoice, "MultiChoice", |_, _, _| Ok(()));

#[pyclass(module = "rcub_rust_compat", subclass)]
pub struct ModuleConfig {
    values: Vec<(String, Py<ConfigValue>)>,
    overrides: HashMap<String, Py<PyAny>>,
}

#[pymethods]
impl ModuleConfig {
    #[new]
    #[pyo3(signature = (*args))]
    fn new(py: Python<'_>, args: &Bound<'_, PyTuple>) -> PyResult<Self> {
        let mut values = Vec::new();
        for arg in args.iter() {
            if let Ok(cv) = arg.extract::<PyRef<'_, ConfigValue>>() {
                values.push((cv.option.clone(), arg.extract::<Py<ConfigValue>>()?));
            } else if let Ok(tuple) = arg.cast::<PyTuple>() {
                // FTG/Hikka triple: (option, default, doc)
                let option: String = tuple.get_item(0)?.extract()?;
                let default = tuple
                    .get_item(1)
                    .map(|v| v.unbind())
                    .unwrap_or_else(|_| py.None());
                let doc = tuple
                    .get_item(2)
                    .map(|v| v.unbind())
                    .unwrap_or_else(|_| py.None());
                let cv = Py::new(
                    py,
                    ConfigValue {
                        option: option.clone(),
                        default,
                        doc,
                        validator: None,
                    },
                )?;
                values.push((option, cv));
            }
        }
        Ok(Self {
            values,
            overrides: HashMap::new(),
        })
    }
    fn __getitem__(&self, py: Python<'_>, key: &str) -> PyResult<Py<PyAny>> {
        if let Some(v) = self.overrides.get(key) {
            return Ok(v.clone_ref(py));
        }
        for (option, cv) in &self.values {
            if option == key {
                return Ok(cv.bind(py).borrow().default.clone_ref(py));
            }
        }
        Err(PyKeyError::new_err(key.to_string()))
    }
    fn __setitem__(
        &mut self,
        py: Python<'_>,
        key: &str,
        value: Py<PyAny>,
    ) -> PyResult<()> {
        for (option, cv) in &self.values {
            if option == key {
                if let Some(validator) = &cv.bind(py).borrow().validator {
                    let v = validator.bind(py);
                    if let Ok(validate) = v.getattr("validate") {
                        validate.call1((value.clone_ref(py),))?;
                    } else if v.is_callable() {
                        v.call1((value.clone_ref(py),))?;
                    }
                }
            }
        }
        self.overrides.insert(key.to_string(), value);
        Ok(())
    }
    #[pyo3(signature = (key, default=None))]
    fn get(
        &self,
        py: Python<'_>,
        key: &str,
        default: Option<Py<PyAny>>,
    ) -> Py<PyAny> {
        self.__getitem__(py, key)
            .unwrap_or_else(|_| default.unwrap_or_else(|| py.None()))
    }
    fn keys(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let list = PyList::new(py, self.values.iter().map(|(k, _)| k.as_str()))?;
        Ok(list.into_any().unbind())
    }
    fn to_dict(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(py);
        for (option, cv) in &self.values {
            let value = self
                .overrides
                .get(option)
                .map(|v| v.clone_ref(py))
                .unwrap_or_else(|| cv.bind(py).borrow().default.clone_ref(py));
            dict.set_item(option, value)?;
        }
        Ok(dict.into_any().unbind())
    }
    fn from_dict(&mut self, py: Python<'_>, data: Py<PyAny>) -> PyResult<()> {
        let dict = data.bind(py);
        if let Ok(dict) = dict.cast::<PyDict>() {
            for (k, v) in dict.iter() {
                if let Ok(key) = k.extract::<String>() {
                    self.overrides.insert(key, v.unbind());
                }
            }
        }
        Ok(())
    }
    fn __contains__(&self, key: &str) -> bool {
        self.values.iter().any(|(k, _)| k == key)
    }
}

// ---------------------------------------------------------------------------
// Database: (owner, key) store with scoped module proxy forms
// (db.get("key"), db.set("key", v), db.pointer("key", []),
// db.delete("key")), buckets (db[owner]), pointer() returning
// PointerDict/List or the scalar itself. FTG frontend below is a
// dict subclass over the same store with awaitable set()/save().
// ---------------------------------------------------------------------------

type DbStore = Arc<Mutex<HashMap<(String, String), Py<PyAny>>>>;

#[pyclass(module = "rcub_rust_compat", subclass)]
#[derive(Clone)]
pub struct Database {
    store: DbStore,
    owner: Option<String>,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            store: Arc::new(Mutex::new(HashMap::new())),
            owner: None,
        }
    }
}

impl Database {
    pub fn scoped(&self, owner: String) -> Self {
        Self { store: self.store.clone(), owner: Some(owner) }
    }
    fn raw_get(&self, py: Python<'_>, owner: &str, key: &str) -> Option<Py<PyAny>> {
        self.store
            .lock()
            .unwrap()
            .get(&(owner.to_string(), key.to_string()))
            .map(|v| v.clone_ref(py))
    }
    fn raw_set(&self, owner: &str, key: &str, value: Py<PyAny>) {
        self.store
            .lock()
            .unwrap()
            .insert((owner.to_string(), key.to_string()), value);
    }
    fn bucket_dict(&self, py: Python<'_>, owner: &str) -> PyResult<Py<PyAny>> {
        let bucket = Py::new(
            py,
            DbBucket {
                store: self.store.clone(),
                owner: owner.to_string(),
            },
        )?;
        let store = self.store.lock().unwrap();
        for ((o, k), v) in store.iter() {
            if o == owner {
                bucket.bind(py).as_super().set_item(k, v.clone_ref(py))?;
            }
        }
        Ok(bucket.into_any())
    }
    fn owners(&self) -> Vec<String> {
        let mut owners: Vec<String> = self
            .store
            .lock()
            .unwrap()
            .keys()
            .map(|(o, _)| o.clone())
            .collect();
        owners.sort();
        owners.dedup();
        owners
    }
}

#[pymethods]
impl Database {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self::default()
    }

    #[getter]
    fn module_name(&self, py: Python<'_>) -> Py<PyAny> {
        match &self.owner {
            Some(owner) => owner
                .clone()
                .into_pyobject(py)
                .map(|s| s.to_owned().into_any().unbind())
                .unwrap_or_else(|_| py.None()),
            None => py.None(),
        }
    }

    #[pyo3(signature = (owner, key=None, default=None))]
    fn get(
        &self,
        py: Python<'_>,
        owner: String,
        key: Option<String>,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        match key {
            Some(key) => Ok(self
                .raw_get(py, &owner, &key)
                .unwrap_or_else(|| default.unwrap_or_else(|| py.None()))),
            None => match &self.owner {
                // Scoped: db.get("key"[, default-as-key?]) — the
                // one-arg form; default stays in `default`.
                Some(scope) => Ok(self
                    .raw_get(py, scope, &owner)
                    .unwrap_or_else(|| default.unwrap_or_else(|| py.None()))),
                // Unscoped: db.get(owner) -> bucket dict.
                None => {
                    let bucket = self.bucket_dict(py, &owner)?;
                    if bucket.bind(py).is_empty()? {
                        Ok(default.unwrap_or(bucket))
                    } else {
                        Ok(bucket)
                    }
                }
            },
        }
    }

    #[pyo3(signature = (owner, key=None, value=None))]
    fn set(
        &self,
        py: Python<'_>,
        owner: String,
        key: Option<Py<PyAny>>,
        value: Option<Py<PyAny>>,
    ) -> PyResult<bool> {
        match (key, value) {
            (Some(key), Some(value)) => {
                let key: String = key.bind(py).extract()?;
                self.raw_set(&owner, &key, value);
            }
            (Some(value), None) => match &self.owner {
                Some(scope) => self.raw_set(scope, &owner, value),
                None => {
                    return Err(PyTypeError::new_err(
                        "db.set(owner, key, value) needs a key",
                    ))
                }
            },
            _ => return Err(PyTypeError::new_err("db.set needs a value")),
        }
        Ok(true)
    }

    #[pyo3(signature = (owner, key=None))]
    fn delete(&self, owner: String, key: Option<String>) -> bool {
        let mut store = self.store.lock().unwrap();
        match key {
            Some(key) => store.remove(&(owner, key)).is_some(),
            None => match &self.owner {
                Some(scope) => store.remove(&(scope.clone(), owner)).is_some(),
                None => {
                    let before = store.len();
                    store.retain(|(o, _), _| o != &owner);
                    store.len() != before
                }
            },
        }
    }

    #[pyo3(signature = (owner, key=None))]
    fn unset(&self, owner: String, key: Option<String>) -> bool {
        self.delete(owner, key)
    }

    #[pyo3(signature = (owner, key=None, default=None, item_type=None))]
    fn pointer(
        &self,
        py: Python<'_>,
        owner: String,
        key: Option<Py<PyAny>>,
        default: Option<Py<PyAny>>,
        item_type: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        // Scoped overload: db.pointer("key", []/{}/default)
        let (owner, key, default) = match &key {
            Some(k) if k.bind(py).is_instance_of::<PyString>() => {
                (owner, k.bind(py).extract::<String>()?, default)
            }
            _ => match &self.owner {
                Some(scope) => {
                    let default = match key {
                        Some(k) => Some(k),
                        None => default,
                    };
                    (scope.clone(), owner, default)
                }
                None => {
                    return Err(PyTypeError::new_err(
                        "db.pointer(owner, key, default) needs a key",
                    ))
                }
            },
        };
        let stored = self.raw_get(py, &owner, &key);
        let value = match stored {
            Some(v) => v,
            None => default.unwrap_or_else(|| py.None()),
        };
        let bound = value.bind(py);
        if bound.cast::<PyDict>().is_ok() {
            return PointerDict::from_store(
                py,
                self.store.clone(),
                owner,
                key,
                bound.clone(),
                item_type,
            );
        }
        if bound.cast::<PyList>().is_ok() {
            return PointerList::from_store(
                py,
                self.store.clone(),
                owner,
                key,
                bound.clone(),
                item_type,
            );
        }
        // Scalar stored/default: the scalar itself.
        Ok(value)
    }

    fn keys(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        match &self.owner {
            Some(scope) => {
                let bucket = self.bucket_dict(py, scope)?;
                Ok(bucket.bind(py).call_method0("keys")?.unbind())
            }
            None => Ok(PyList::new(py, self.owners())?.into_any().unbind()),
        }
    }

    fn values(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let out = PyList::empty(py);
        match &self.owner {
            Some(scope) => {
                let bucket = self.bucket_dict(py, scope)?;
                for v in bucket.bind(py).cast::<PyDict>()?.values() {
                    out.append(v)?;
                }
            }
            None => {
                for owner in self.owners() {
                    out.append(self.bucket_dict(py, &owner)?)?;
                }
            }
        }
        Ok(out.into_any().unbind())
    }

    fn items(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let out = PyList::empty(py);
        match &self.owner {
            Some(scope) => {
                let bucket = self.bucket_dict(py, scope)?;
                for (k, v) in bucket.bind(py).cast::<PyDict>()?.iter() {
                    out.append((k, v))?;
                }
            }
            None => {
                for owner in self.owners() {
                    out.append((owner.clone(), self.bucket_dict(py, &owner)?))?;
                }
            }
        }
        Ok(out.into_any().unbind())
    }

    fn __contains__(&self, owner: String) -> bool {
        match &self.owner {
            Some(scope) => self
                .store
                .lock()
                .unwrap()
                .contains_key(&(scope.clone(), owner)),
            None => self.owners().contains(&owner),
        }
    }

    fn __getitem__(&self, py: Python<'_>, owner: String) -> PyResult<Py<PyAny>> {
        let owner = match &self.owner {
            Some(scope) if scope != &owner => owner,
            _ => owner,
        };
        let bucket = Py::new(
            py,
            DbBucket { store: self.store.clone(), owner: owner.clone() },
        )?;
        let bound = bucket.bind(py);
        let dict = self.bucket_dict(py, &owner)?;
        if let Ok(dict) = dict.bind(py).cast::<PyDict>() {
            for (k, v) in dict.iter() {
                bound.as_super().set_item(k, v)?;
            }
        }
        Ok(bucket.into_any())
    }

    fn __delitem__(&self, owner: String) {
        self.delete(owner, None);
    }

    #[pyo3(signature = (owner=None))]
    fn clear(&self, owner: Option<String>) -> bool {
        let mut store = self.store.lock().unwrap();
        match owner.or_else(|| self.owner.clone()) {
            Some(owner) => {
                store.retain(|(o, _), _| o != &owner);
            }
            None => store.clear(),
        }
        true
    }

    #[pyo3(signature = (owner, data=None))]
    fn update(
        &self,
        py: Python<'_>,
        owner: Bound<'_, PyAny>,
        data: Option<Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        if let Some(data) = data {
            if let Ok(dict) = data.cast::<PyDict>() {
                let owner: String = owner.extract()?;
                for (k, v) in dict.iter() {
                    if let Ok(k) = k.extract::<String>() {
                        self.raw_set(&owner, &k, v.unbind());
                    }
                }
                return Ok(true);
            }
        }
        if let Ok(dict) = owner.cast::<PyDict>() {
            for (name, bucket) in dict.iter() {
                if let (Ok(name), Ok(bucket)) =
                    (name.extract::<String>(), bucket.cast::<PyDict>())
                {
                    for (k, v) in bucket.iter() {
                        if let Ok(k) = k.extract::<String>() {
                            self.raw_set(&name, &k, v.unbind());
                        }
                    }
                }
            }
            return Ok(true);
        }
        Ok(false)
    }

    #[pyo3(signature = (db_data=None))]
    fn process_db_autofix(
        &self,
        py: Python<'_>,
        db_data: Option<Py<PyAny>>,
    ) -> Py<PyAny> {
        db_data.unwrap_or_else(|| {
            true.into_pyobject(py)
                .map(|v| v.to_owned().into_any().unbind())
                .unwrap_or_else(|_| py.None())
        })
    }

    #[pyo3(signature = (*_args, **_kwargs))]
    fn preload(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }

    fn save(&self) -> bool {
        true
    }
    fn flush(&self) -> bool {
        true
    }

    // Sidecar bucket helpers (db.bucket_update(owner, {...}) etc.)
    #[pyo3(signature = (owner, data=None))]
    fn bucket_update(
        &self,
        py: Python<'_>,
        owner: Bound<'_, PyAny>,
        data: Option<Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        self.update(py, owner, data)
    }
    #[pyo3(signature = (key, default=None))]
    fn bucket_pop(
        &self,
        py: Python<'_>,
        key: String,
        default: Option<Py<PyAny>>,
    ) -> Py<PyAny> {
        let owner = self.owner.clone().unwrap_or_default();
        match self.raw_get(py, &owner, &key) {
            Some(v) => {
                self.delete(owner, Some(key));
                v
            }
            None => default.unwrap_or_else(|| py.None()),
        }
    }
}

/// db[owner] bucket: dict whose mutations persist per key.
#[pyclass(module = "rcub_rust_compat", subclass, extends = PyDict, name = "DbBucket")]
pub struct DbBucket {
    store: DbStore,
    owner: String,
}

impl DbBucket {
    fn persist(&self, key: &Bound<'_, PyAny>, value: Py<PyAny>) {
        if let Ok(key) = key.extract::<String>() {
            self.store
                .lock()
                .unwrap()
                .insert((self.owner.clone(), key), value);
        }
    }
    fn unpersist(&self, key: &Bound<'_, PyAny>) {
        if let Ok(key) = key.extract::<String>() {
            self.store.lock().unwrap().remove(&(self.owner.clone(), key));
        }
    }
}

#[pymethods]
impl DbBucket {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self {
            store: Arc::new(Mutex::new(HashMap::new())),
            owner: String::new(),
        }
    }
    fn __setitem__(
        slf: Bound<'_, Self>,
        key: Bound<'_, PyAny>,
        value: Py<PyAny>,
    ) -> PyResult<()> {
        slf.as_super().set_item(key.clone(), value.clone_ref(slf.py()))?;
        slf.borrow().persist(&key, value);
        Ok(())
    }
    fn __delitem__(slf: Bound<'_, Self>, key: Bound<'_, PyAny>) -> PyResult<()> {
        slf.as_super().del_item(key.clone())?;
        slf.borrow().unpersist(&key);
        Ok(())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn update(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let merged = PyDict::new(slf.py());
        merged.call_method("update", args, kwargs)?;
        for (k, v) in merged.iter() {
            slf.as_super().set_item(k.clone(), v.clone())?;
            slf.borrow().persist(&k, v.unbind());
        }
        Ok(())
    }
    #[pyo3(signature = (key, *args))]
    fn pop(
        slf: Bound<'_, Self>,
        key: Bound<'_, PyAny>,
        args: &Bound<'_, PyTuple>,
    ) -> PyResult<Py<PyAny>> {
        let existed = slf.as_super().contains(key.clone())?;
        let mut call_args = vec![key.clone().unbind()];
        call_args.extend(args.iter().map(|a| a.unbind()));
        let result = slf
            .as_super()
            .call_method1("pop", PyTuple::new(slf.py(), call_args)?)?;
        if existed {
            slf.borrow().unpersist(&key);
        }
        Ok(result.unbind())
    }
    fn popitem(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let result = slf.as_super().call_method0("popitem")?;
        if let Ok(key) = result.get_item(0) {
            slf.borrow().unpersist(&key);
        }
        Ok(result.unbind())
    }
    fn clear(slf: Bound<'_, Self>) -> PyResult<()> {
        let keys: Vec<Py<PyAny>> =
            slf.as_super().keys().iter().map(|k| k.unbind()).collect();
        slf.as_super().clear();
        for key in keys {
            slf.borrow().unpersist(key.bind(slf.py()));
        }
        Ok(())
    }
    #[pyo3(signature = (key, default=None))]
    fn setdefault(
        slf: Bound<'_, Self>,
        key: Bound<'_, PyAny>,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        if let Ok(Some(existing)) = slf.as_super().get_item(key.clone()) {
            return Ok(existing.unbind());
        }
        let value = default.unwrap_or_else(|| py.None());
        slf.as_super().set_item(key.clone(), value.clone_ref(py))?;
        slf.borrow().persist(&key, value.clone_ref(py));
        Ok(value)
    }
}

// ---------------------------------------------------------------------------
// FTG database frontend (friendly_telegram/database/frontend.py):
// dict flushed to a backend; set()/save() return a NotifyingFuture.
// Backends: None -> shared in-memory store (separate facades see
// each other), a Database-like object (get/set owner,key), or an
// upstream-style backend with do_download/do_upload (JSON).
// LocalBackend is a real JSON file backend; CloudBackend delegates
// to the shared store (kernel persistence owns the channel).
// ---------------------------------------------------------------------------

fn ftg_shared_store() -> DbStore {
    use std::sync::OnceLock;
    static STORE: OnceLock<DbStore> = OnceLock::new();
    STORE
        .get_or_init(|| Arc::new(Mutex::new(HashMap::new())))
        .clone()
}

/// database.frontend.NotifyingFuture: on_await fires when awaited.
#[pyclass(module = "rcub_rust_compat", subclass, name = "NotifyingFuture")]
pub struct NotifyingFuture {
    value: Py<PyAny>,
    #[pyo3(get, set)]
    on_await: Option<Py<PyAny>>,
    done: bool,
}

#[pymethods]
impl NotifyingFuture {
    #[new]
    #[pyo3(signature = (*args, **kwargs))]
    fn new(
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        let _ = args;
        Self {
            value: true
                .into_pyobject(py)
                .map(|v| v.to_owned().into_any().unbind())
                .unwrap_or_else(|_| py.None()),
            on_await: kwargs
                .and_then(|k| k.get_item("on_await").ok().flatten())
                .map(|v| v.unbind()),
            done: false,
        }
    }
    fn __await__(mut slf: PyRefMut<'_, Self>) -> PyResult<PyRefMut<'_, Self>> {
        if let Some(callback) = &slf.on_await {
            let py = slf.py();
            let callback = callback.clone_ref(py);
            callback.bind(py).call0()?;
        }
        slf.done = true;
        Ok(slf)
    }
    fn __next__(mut slf: PyRefMut<'_, Self>) -> PyResult<Py<PyAny>> {
        if slf.done {
            return Err(PyStopIteration::new_err(slf.value.clone_ref(slf.py())));
        }
        slf.done = true;
        Err(PyStopIteration::new_err(slf.value.clone_ref(slf.py())))
    }
    fn done(&self) -> bool {
        true
    }
    fn result(&self, py: Python<'_>) -> Py<PyAny> {
        self.value.clone_ref(py)
    }
    fn set_result(&mut self, value: Py<PyAny>) {
        self.value = value;
    }
    fn add_done_callback(&self, py: Python<'_>, callback: Py<PyAny>) -> PyResult<()> {
        // Already resolved: upstream Future schedules it; calling
        // inline keeps the observable effect without a loop.
        let _ = callback.bind(py).call1((self.value.clone_ref(py),));
        Ok(())
    }
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = PyDict, name = "FTGDatabase")]
pub struct FtgDatabase {
    backend: Option<Py<PyAny>>,
    noop: bool,
    store: DbStore,
}

impl FtgDatabase {
    fn backend_get(
        &self,
        py: Python<'_>,
        owner: &str,
        key: Option<&str>,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        if let Some(backend) = &self.backend {
            let backend = backend.bind(py);
            if backend.hasattr("get")? {
                let result = match key {
                    Some(key) => backend.call_method1(
                        "get",
                        (owner, key, default.as_ref().map(|d| d.clone_ref(py))),
                    ),
                    None => backend.call_method1("get", (owner,)),
                };
                if let Ok(result) = result {
                    return Ok(result.unbind());
                }
            }
        }
        let store = self.store.lock().unwrap();
        match key {
            Some(key) => Ok(store
                .get(&(owner.to_string(), key.to_string()))
                .map(|v| v.clone_ref(py))
                .unwrap_or_else(|| default.unwrap_or_else(|| py.None()))),
            None => {
                let dict = PyDict::new(py);
                for ((o, k), v) in store.iter() {
                    if o == owner {
                        dict.set_item(k, v.clone_ref(py))?;
                    }
                }
                if dict.is_empty() {
                    Ok(default.unwrap_or_else(|| dict.into_any().unbind()))
                } else {
                    Ok(dict.into_any().unbind())
                }
            }
        }
    }
    fn backend_set(&self, py: Python<'_>, owner: &str, key: &str, value: Py<PyAny>) {
        if let Some(backend) = &self.backend {
            let backend = backend.bind(py);
            if backend.hasattr("set").unwrap_or(false) {
                let _ = backend.call_method1("set", (owner, key, value));
                return;
            }
        }
        self.store
            .lock()
            .unwrap()
            .insert((owner.to_string(), key.to_string()), value);
    }
    fn owners(&self, py: Python<'_>) -> Vec<String> {
        if let Some(backend) = &self.backend {
            if let Ok(keys) = backend.bind(py).call_method0("keys") {
                if let Ok(keys) = keys.extract::<Vec<String>>() {
                    return keys;
                }
            }
        }
        let mut owners: Vec<String> = self
            .store
            .lock()
            .unwrap()
            .keys()
            .map(|(o, _)| o.clone())
            .collect();
        owners.sort();
        owners.dedup();
        owners
    }
}

#[pymethods]
impl FtgDatabase {
    #[new]
    #[pyo3(signature = (backend=None, noop=false))]
    fn new(backend: Option<Py<PyAny>>, noop: bool) -> Self {
        Self { backend, noop, store: ftg_shared_store() }
    }
    #[pyo3(signature = (backend=None, noop=false))]
    fn __init__(&mut self, backend: Option<Py<PyAny>>, noop: bool) {
        if backend.is_some() {
            self.backend = backend;
        }
        self.noop = noop;
    }

    #[pyo3(signature = (*_args, **_kwargs))]
    fn init(
        slf: Bound<'_, Self>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        // Async upstream; the store is already live, so resolve
        // immediately with self. Backend do_download JSON is
        // loaded by reload().
        Ok(AwaitableValue::new(slf.py(), slf.into_any())?.into_any())
    }

    fn save(&self, py: Python<'_>) -> PyResult<Py<NotifyingFuture>> {
        if let Some(backend) = &self.backend {
            let backend = backend.bind(py);
            if backend.hasattr("save").unwrap_or(false) {
                let _ = backend.call_method0("save");
            }
        }
        Py::new(
            py,
            NotifyingFuture {
                value: true.into_pyobject(py)?.to_owned().into_any().unbind(),
                on_await: None,
                done: false,
            },
        )
    }

    #[pyo3(signature = (owner, key=None, default=None))]
    fn get(
        &self,
        py: Python<'_>,
        owner: String,
        key: Option<String>,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        self.backend_get(py, &owner, key.as_deref(), default)
    }

    #[pyo3(signature = (owner, key, value=None))]
    fn set(
        slf: Bound<'_, Self>,
        owner: String,
        key: String,
        value: Option<Py<PyAny>>,
    ) -> PyResult<Py<NotifyingFuture>> {
        let py = slf.py();
        let value = value.unwrap_or_else(|| py.None());
        if !slf.borrow().noop {
            slf.borrow().backend_set(py, &owner, &key, value.clone_ref(py));
            let bucket = match slf.as_super().get_item(&owner)? {
                Some(bucket) => bucket,
                None => {
                    let bucket = PyDict::new(py).into_any();
                    slf.as_super().set_item(&owner, bucket.clone())?;
                    bucket
                }
            };
            bucket.set_item(&key, value)?;
        }
        slf.borrow().save(py)
    }

    #[pyo3(signature = (owner, key=None))]
    fn delete(&self, py: Python<'_>, owner: String, key: Option<String>) -> bool {
        if let Some(backend) = &self.backend {
            let backend = backend.bind(py);
            if backend.hasattr("delete").unwrap_or(false) {
                let _ = match &key {
                    Some(key) => backend.call_method1("delete", (owner.clone(), key.clone())),
                    None => backend.call_method1("delete", (owner.clone(),)),
                };
            }
        }
        let mut store = self.store.lock().unwrap();
        match key {
            Some(key) => store.remove(&(owner, key)).is_some(),
            None => {
                let before = store.len();
                store.retain(|(o, _), _| o != &owner);
                store.len() != before
            }
        }
    }

    #[pyo3(signature = (owner, key, default=None, item_type=None))]
    fn pointer(
        &self,
        py: Python<'_>,
        owner: String,
        key: String,
        default: Option<Py<PyAny>>,
        item_type: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        if let Some(backend) = &self.backend {
            let backend = backend.bind(py);
            if backend.hasattr("pointer").unwrap_or(false) {
                if let Ok(result) = backend.call_method1(
                    "pointer",
                    (owner.clone(), key.clone(), default.as_ref().map(|d| d.clone_ref(py)), item_type.as_ref().map(|t| t.clone_ref(py))),
                ) {
                    return Ok(result.unbind());
                }
            }
        }
        let value = self.backend_get(py, &owner, Some(&key), default)?;
        let bound = value.bind(py);
        if bound.cast::<PyDict>().is_ok() {
            return PointerDict::from_store(
                py,
                self.store.clone(),
                owner,
                key,
                bound.clone(),
                item_type,
            );
        }
        if bound.cast::<PyList>().is_ok() {
            return PointerList::from_store(
                py,
                self.store.clone(),
                owner,
                key,
                bound.clone(),
                item_type,
            );
        }
        Ok(value)
    }

    #[pyo3(signature = (*_args, **_kwargs))]
    fn reload(
        slf: Bound<'_, Self>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        // do_download backends: JSON snapshot into the dict view
        // and the shared store.
        let backend = slf.borrow().backend.as_ref().map(|b| b.clone_ref(py));
        if let Some(backend) = backend {
            let backend = backend.bind(py);
            if backend.hasattr("do_download").unwrap_or(false) {
                if let Ok(raw) = backend.call_method0("do_download") {
                    let raw = if raw.hasattr("__await__")? {
                        // Cannot await sync here; leave for the
                        // caller's loop via init() in production.
                        raw
                    } else {
                        raw
                    };
                    if let Ok(text) = raw.extract::<String>() {
                        if let Ok(parsed) =
                            serde_json::from_str::<serde_json::Value>(&text)
                        {
                            if let Some(map) = parsed.as_object() {
                                for (owner, bucket) in map {
                                    if let Some(bucket) = bucket.as_object() {
                                        for (k, v) in bucket {
                                            let value = json_to_py(py, v)?;
                                            slf.borrow().backend_set(
                                                py,
                                                owner,
                                                k,
                                                value,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(AwaitableValue::new(py, slf.into_any())?.into_any())
    }

    #[pyo3(signature = (*args, **kwargs))]
    fn store_asset(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        if let Some(backend) = &self.backend {
            let backend = backend.bind(py);
            if backend.hasattr("store_asset").unwrap_or(false) {
                let result = backend.call_method("store_asset", args, kwargs)?;
                return ensure_awaitable(py, result.unbind());
            }
        }
        Err(PyNotImplementedError::new_err(
            "ftg database.store_asset: no asset channel in this runtime",
        ))
    }

    #[pyo3(signature = (*args, **kwargs))]
    fn fetch_asset(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        if let Some(backend) = &self.backend {
            let backend = backend.bind(py);
            if backend.hasattr("fetch_asset").unwrap_or(false) {
                let result = backend.call_method("fetch_asset", args, kwargs)?;
                return ensure_awaitable(py, result.unbind());
            }
        }
        Ok(AwaitableValue::none(py)?.into_any())
    }

    fn keys(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(PyList::new(py, self.owners(py))?.into_any().unbind())
    }
    fn __contains__(&self, py: Python<'_>, owner: String) -> bool {
        self.owners(py).contains(&owner)
    }
    fn __getitem__(&self, py: Python<'_>, owner: String) -> PyResult<Py<PyAny>> {
        let bucket = self.backend_get(py, &owner, None, None)?;
        if bucket.bind(py).cast::<PyDict>().map(|d| d.is_empty()).unwrap_or(true)
            && !self.owners(py).contains(&owner)
        {
            return Err(PyKeyError::new_err(owner));
        }
        Ok(bucket)
    }

    // Later-FTG async forms.
    #[pyo3(signature = (module, key, default=None))]
    fn db_get(
        &self,
        py: Python<'_>,
        module: String,
        key: String,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let value = self.backend_get(py, &module, Some(&key), default)?;
        Ok(AwaitableValue::new(py, value.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (module, key, value))]
    fn db_set(
        slf: Bound<'_, Self>,
        module: String,
        key: String,
        value: Py<PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        Self::set(slf, module, key, Some(value))?;
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (module, key))]
    fn db_delete(
        &self,
        py: Python<'_>,
        module: String,
        key: String,
    ) -> PyResult<Py<PyAny>> {
        let deleted = self.delete(py, module, Some(key));
        Ok(AwaitableValue::new(
            py,
            deleted.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (module, key, default=None))]
    fn async_get(
        &self,
        py: Python<'_>,
        module: String,
        key: String,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        self.db_get(py, module, key, default)
    }
    #[pyo3(signature = (module, key, value))]
    fn async_set(
        slf: Bound<'_, Self>,
        module: String,
        key: String,
        value: Py<PyAny>,
    ) -> PyResult<Py<PyAny>> {
        Self::db_set(slf, module, key, value)
    }
}

fn json_to_py(py: Python<'_>, value: &serde_json::Value) -> PyResult<Py<PyAny>> {
    Ok(match value {
        serde_json::Value::Null => py.None(),
        serde_json::Value::Bool(b) => {
            b.into_pyobject(py)?.to_owned().into_any().unbind()
        }
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.into_pyobject(py)?.to_owned().into_any().unbind()
            } else {
                n.as_f64()
                    .unwrap_or_default()
                    .into_pyobject(py)?
                    .to_owned()
                    .into_any()
                    .unbind()
            }
        }
        serde_json::Value::String(s) => {
            s.clone().into_pyobject(py)?.to_owned().into_any().unbind()
        }
        serde_json::Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(json_to_py(py, item)?)?;
            }
            list.into_any().unbind()
        }
        serde_json::Value::Object(map) => {
            let dict = PyDict::new(py);
            for (k, v) in map {
                dict.set_item(k, json_to_py(py, v)?)?;
            }
            dict.into_any().unbind()
        }
    })
}

fn py_to_json(value: &Bound<'_, PyAny>) -> serde_json::Value {
    if value.is_none() {
        return serde_json::Value::Null;
    }
    if let Ok(b) = value.extract::<bool>() {
        if value.is_instance_of::<pyo3::types::PyBool>() {
            return serde_json::Value::Bool(b);
        }
    }
    if let Ok(i) = value.extract::<i64>() {
        return serde_json::Value::Number(i.into());
    }
    if let Ok(f) = value.extract::<f64>() {
        if let Some(n) = serde_json::Number::from_f64(f) {
            return serde_json::Value::Number(n);
        }
    }
    if let Ok(s) = value.extract::<String>() {
        return serde_json::Value::String(s);
    }
    if let Ok(dict) = value.cast::<PyDict>() {
        let mut map = serde_json::Map::new();
        for (k, v) in dict.iter() {
            if let Ok(k) = k.extract::<String>() {
                map.insert(k, py_to_json(&v));
            }
        }
        return serde_json::Value::Object(map);
    }
    if let Ok(list) = value.cast::<PyList>() {
        return serde_json::Value::Array(
            list.iter().map(|v| py_to_json(&v)).collect(),
        );
    }
    if let Ok(tuple) = value.cast::<PyTuple>() {
        return serde_json::Value::Array(
            tuple.iter().map(|v| py_to_json(&v)).collect(),
        );
    }
    serde_json::Value::String(value.str().map(|s| s.to_string()).unwrap_or_default())
}

/// database.local_backend.LocalBackend: JSON file backend.
#[pyclass(module = "rcub_rust_compat", subclass, name = "LocalBackend")]
pub struct FtgLocalBackend {
    filename: Option<String>,
}

#[pymethods]
impl FtgLocalBackend {
    #[new]
    #[pyo3(signature = (client=None, filename=None))]
    fn new(client: Option<Py<PyAny>>, filename: Option<String>) -> Self {
        let _ = client;
        Self { filename }
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn init(
        slf: Bound<'_, Self>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        {
            let mut borrowed = slf.borrow_mut();
            if borrowed.filename.is_none() {
                borrowed.filename = Some("ftg-database.json".to_string());
            }
            let filename = borrowed.filename.clone().unwrap();
            if !std::path::Path::new(&filename).exists() {
                std::fs::write(&filename, "{}")
                    .map_err(|e| PyValueError::new_err(e.to_string()))?;
            }
        }
        Ok(AwaitableValue::new(py, slf.into_any())?.into_any())
    }
    fn do_download(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let filename = slf
            .borrow()
            .filename
            .clone()
            .unwrap_or_else(|| "ftg-database.json".to_string());
        let text = std::fs::read_to_string(&filename).unwrap_or_else(|_| "{}".into());
        Ok(AwaitableValue::new(
            py,
            text.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    fn do_upload(slf: Bound<'_, Self>, data: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let filename = slf
            .borrow()
            .filename
            .clone()
            .unwrap_or_else(|| "ftg-database.json".to_string());
        let text = match data.extract::<String>() {
            Ok(text) => text,
            Err(_) => py_to_json(&data).to_string(),
        };
        std::fs::write(&filename, text)
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn store_asset(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn fetch_asset(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
}

/// database.backend.CloudBackend: delegates to the shared store;
/// the private-channel storage is kernel-owned in RCUB.
#[pyclass(module = "rcub_rust_compat", subclass, name = "CloudBackend")]
pub struct FtgCloudBackend {
    store: DbStore,
}

#[pymethods]
impl FtgCloudBackend {
    #[new]
    #[pyo3(signature = (client=None))]
    fn new(client: Option<Py<PyAny>>) -> Self {
        let _ = client;
        Self { store: ftg_shared_store() }
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn init(
        slf: Bound<'_, Self>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::new(slf.py(), slf.into_any())?.into_any())
    }
    fn do_download(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut root = serde_json::Map::new();
        let store = self.store.lock().unwrap();
        for ((owner, key), value) in store.iter() {
            let bucket = root
                .entry(owner.clone())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            if let Some(bucket) = bucket.as_object_mut() {
                bucket.insert(key.clone(), py_to_json(value.bind(py)));
            }
        }
        let text = serde_json::Value::Object(root).to_string();
        Ok(AwaitableValue::new(
            py,
            text.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    fn do_upload(&self, py: Python<'_>, data: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let parsed: serde_json::Value = match data.extract::<String>() {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| PyValueError::new_err(e.to_string()))?,
            Err(_) => py_to_json(&data),
        };
        if let Some(map) = parsed.as_object() {
            for (owner, bucket) in map {
                if let Some(bucket) = bucket.as_object() {
                    for (k, v) in bucket {
                        let value = json_to_py(py, v)?;
                        self.store
                            .lock()
                            .unwrap()
                            .insert((owner.clone(), k.clone()), value);
                    }
                }
            }
        }
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn store_asset(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = py;
        Err(PyNotImplementedError::new_err(
            "ftg CloudBackend.store_asset: no asset channel",
        ))
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn fetch_asset(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
}

// ---------------------------------------------------------------------------
// Inline manager + units + types (hikka/heroku inline/*, FTG inline,
// ataraxia inline screens/manager). Forms are recorded as units
// with normalized button rows; rendering/sending stays kernel-side
// (inline.rs) once dispatch routes through this layer. Callback
// buttons get pressable tokens registered in the unit table.
// ---------------------------------------------------------------------------

fn convert_button(py: Python<'_>, button: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if button.is_none()
        || button.is_instance_of::<PyDict>()
        || button.is_instance_of::<PyString>()
        || button.is_instance_of::<PyList>()
        || button.is_instance_of::<PyTuple>()
    {
        return Ok(button.unbind());
    }
    for method_name in ["model_dump", "dict", "to_python", "to_dict"] {
        if let Ok(method) = button.getattr(method_name) {
            if method.is_callable() {
                let kwargs = PyDict::new(py);
                let _ = kwargs.set_item("exclude_none", true);
                let result = if method_name == "model_dump" || method_name == "dict" {
                    method.call((), Some(&kwargs)).or_else(|_| method.call0())
                } else {
                    method.call0()
                };
                if let Ok(data) = result {
                    if let Ok(dict) = data.cast::<PyDict>() {
                        if dict.get_item("text")?.is_some() {
                            let out = PyDict::new(py);
                            for (k, v) in dict.iter() {
                                if !v.is_none() {
                                    out.set_item(k, v)?;
                                }
                            }
                            return Ok(out.into_any().unbind());
                        }
                    }
                }
            }
        }
    }
    if let Ok(text) = button.getattr("text") {
        if !text.is_none() {
            let out = PyDict::new(py);
            out.set_item("text", text)?;
            for attr in [
                "url", "data", "callback_data", "switch_inline_query",
                "switch_inline_query_current_chat", "web_app", "copy_text",
                "style", "emoji_id",
            ] {
                if let Ok(value) = button.getattr(attr) {
                    if !value.is_none() {
                        out.set_item(attr, value)?;
                    }
                }
            }
            return Ok(out.into_any().unbind());
        }
    }
    Ok(button.unbind())
}

/// Hikka dialect: a flat button list is ONE row.
fn prepare_buttons(py: Python<'_>, buttons: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if buttons.is_none() {
        return Ok(py.None());
    }
    if let Ok(dict) = buttons.cast::<PyDict>() {
        for key in ["inline_keyboard", "buttons", "rows", "keyboard"] {
            if let Ok(Some(rows)) = dict.get_item(key) {
                return prepare_buttons(py, rows);
            }
        }
        return convert_button(py, buttons);
    }
    if let Ok(builder) = buttons.cast::<InlineMarkupBuilder>() {
        let rows = InlineMarkupBuilder::build(builder.clone())?;
        return prepare_buttons(py, rows.bind(py).clone());
    }
    let is_seq = buttons.cast::<PyList>().is_ok() || buttons.cast::<PyTuple>().is_ok();
    if !is_seq {
        for attr in ["inline_keyboard", "buttons", "rows", "keyboard"] {
            if let Ok(value) = buttons.getattr(attr) {
                if !value.is_none() {
                    return prepare_buttons(py, value);
                }
            }
        }
        return convert_button(py, buttons);
    }
    let items: Vec<Bound<'_, PyAny>> = buttons.try_iter()?.collect::<PyResult<_>>()?;
    if items.is_empty() {
        return Ok(PyList::empty(py).into_any().unbind());
    }
    let first_is_row = items[0].cast::<PyList>().is_ok()
        || items[0].cast::<PyTuple>().is_ok();
    let out = PyList::empty(py);
    if !first_is_row {
        let row = PyList::empty(py);
        for item in items {
            row.append(convert_button(py, item)?)?;
        }
        out.append(row)?;
        return Ok(out.into_any().unbind());
    }
    for item in items {
        let row = PyList::empty(py);
        if item.cast::<PyList>().is_ok() || item.cast::<PyTuple>().is_ok() {
            for sub in item.try_iter()? {
                row.append(convert_button(py, sub?)?)?;
            }
        } else {
            row.append(convert_button(py, item)?)?;
        }
        out.append(row)?;
    }
    Ok(out.into_any().unbind())
}

fn normalize_button_row(
    py: Python<'_>,
    row: &Bound<'_, PyAny>,
    unit_id: &str,
    units: &Arc<Mutex<HashMap<String, Py<PyAny>>>>,
) -> PyResult<Py<PyAny>> {
    let out = PyList::empty(py);
    let items: Vec<Bound<'_, PyAny>> = match row.try_iter() {
        Ok(iter) => iter.collect::<PyResult<_>>()?,
        Err(_) => vec![row.clone()],
    };
    for item in items {
        let converted = convert_button(py, item)?;
        let converted = converted.bind(py);
        if let Ok(text) = converted.extract::<String>() {
            let dict = PyDict::new(py);
            dict.set_item("text", text)?;
            out.append(dict)?;
            continue;
        }
        if let Ok(dict) = converted.cast::<PyDict>() {
            let normalized = PyDict::new(py);
            for (k, v) in dict.iter() {
                normalized.set_item(k, v)?;
            }
            // Callable callback -> pressable token in the unit table.
            if let Ok(Some(callback)) = normalized.get_item("callback") {
                if callback.is_callable() {
                    let token = format!(
                        "rcub_cb_{}_{}",
                        unit_id,
                        units.lock().unwrap().len()
                    );
                    units.lock().unwrap().insert(token.clone(), callback.unbind());
                    normalized.set_item("data", token)?;
                    normalized.del_item("callback")?;
                }
            }
            if let Ok(Some(data)) = normalized.get_item("callback_data") {
                normalized.set_item("data", data)?;
            }
            out.append(normalized)?;
            continue;
        }
        out.append(converted.clone())?;
    }
    Ok(out.into_any().unbind())
}

fn normalize_rows(
    py: Python<'_>,
    buttons: Bound<'_, PyAny>,
    unit_id: &str,
    units: &Arc<Mutex<HashMap<String, Py<PyAny>>>>,
) -> PyResult<Py<PyAny>> {
    let prepared = prepare_buttons(py, buttons)?;
    let prepared = prepared.bind(py);
    let out = PyList::empty(py);
    if prepared.is_none() {
        return Ok(out.into_any().unbind());
    }
    if let Ok(rows) = prepared.cast::<PyList>() {
        for row in rows.iter() {
            out.append(normalize_button_row(py, &row, unit_id, units)?)?;
        }
    }
    Ok(out.into_any().unbind())
}

fn sanitise_text_impl(text: &str) -> String {
    // _hh_sanitise_text: drop NUL, unwrap <tg-emoji>, drop <emoji>.
    let text = text.replace('\0', "");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    loop {
        let lower = rest.to_lowercase();
        if let Some(start) = lower.find("<tg-emoji") {
            if let Some(tag_end) = rest[start..].find('>') {
                let inner_start = start + tag_end + 1;
                if let Some(close) = lower[inner_start..].find("</tg-emoji>") {
                    out.push_str(&rest[..start]);
                    out.push_str(&rest[inner_start..inner_start + close]);
                    rest = &rest[inner_start + close + "</tg-emoji>".len()..];
                    continue;
                }
            }
        }
        break;
    }
    out.push_str(rest);
    // Drop <emoji ...> / </emoji> tags.
    let mut cleaned = String::with_capacity(out.len());
    let mut rest = out.as_str();
    loop {
        let lower = rest.to_lowercase();
        let open = lower.find("<emoji");
        let close = lower.find("</emoji");
        let start = [open, close].into_iter().flatten().min();
        match start {
            Some(start) => {
                if let Some(tag_end) = rest[start..].find('>') {
                    cleaned.push_str(&rest[..start]);
                    rest = &rest[start + tag_end + 1..];
                    continue;
                }
                break;
            }
            None => break,
        }
    }
    cleaned.push_str(rest);
    cleaned.trim().to_string()
}

#[pyclass(module = "rcub_rust_compat", subclass)]
#[derive(Clone, Default)]
pub struct InlineManager {
    pub forms: Arc<Mutex<Vec<String>>>,
    pub units: Arc<Mutex<HashMap<String, Py<PyAny>>>>,
    fsm: Arc<Mutex<HashMap<String, Py<PyAny>>>>,
    bot_handlers: Arc<Mutex<Vec<Py<PyAny>>>>,
    bot_username: Arc<Mutex<String>>,
    bot_id: Arc<Mutex<i64>>,
    init_complete: Arc<Mutex<bool>>,
}

impl InlineManager {
    fn record(&self, kind: &str, args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) {
        let text = args
            .iter()
            .find_map(|v| v.extract::<String>().ok())
            .unwrap_or_default();
        self.forms.lock().unwrap().push(format!("{kind}:{text}"));
    }

    fn make_unit(
        &self,
        py: Python<'_>,
        kind: &str,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.record(kind, args, kwargs);
        let unit_id = format!("unit_{}", self.units.lock().unwrap().len() + 1);
        // Text: first string arg or text=/caption= kwarg.
        let mut text = args
            .iter()
            .find_map(|v| v.extract::<String>().ok())
            .unwrap_or_default();
        let mut buttons: Option<Py<PyAny>> = None;
        // Buttons: a list arg that is not the message, or
        // reply_markup=/buttons=/custom_buttons= kwargs.
        for arg in args.iter() {
            if arg.cast::<PyList>().is_ok() || arg.cast::<PyTuple>().is_ok() {
                buttons = Some(arg.unbind());
            }
        }
        if let Some(kwargs) = kwargs {
            for key in ["text", "caption", "html"] {
                if let Ok(Some(v)) = kwargs.get_item(key) {
                    if let Ok(v) = v.extract::<String>() {
                        text = v;
                    }
                }
            }
            for key in ["reply_markup", "buttons", "custom_buttons", "markup"] {
                if let Ok(Some(v)) = kwargs.get_item(key) {
                    if !v.is_none() {
                        buttons = Some(v.unbind());
                    }
                }
            }
        }
        let rows = match buttons {
            Some(buttons) => normalize_rows(py, buttons.bind(py).clone(), &unit_id, &self.units)?,
            None => PyList::empty(py).into_any().unbind(),
        };
        let form = PyDict::new(py);
        form.set_item("text", text.clone())?;
        form.set_item("buttons", rows)?;
        form.set_item("kind", kind)?;
        self.units
            .lock()
            .unwrap()
            .insert(unit_id.clone(), form.clone().into_any().unbind());
        let message = Py::new(
            py,
            InlineMessage {
                text,
                unit_id: Some(unit_id),
                form: Some(form.into_any().unbind()),
                ..Default::default()
            },
        )?;
        Ok(message.into_any())
    }
}

#[pymethods]
impl InlineManager {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self::default()
    }

    #[getter]
    fn bot_username(&self) -> String {
        self.bot_username.lock().unwrap().clone()
    }
    #[setter]
    fn set_bot_username(&self, value: String) {
        *self.bot_username.lock().unwrap() = value;
    }
    #[getter]
    fn bot_id(&self) -> i64 {
        let stored = *self.bot_id.lock().unwrap();
        if stored != 0 {
            return stored;
        }
        std::env::var("RCUB_INLINE_BOT_ID")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    }
    #[setter]
    fn set_bot_id(&self, value: i64) {
        *self.bot_id.lock().unwrap() = value;
    }
    #[getter]
    fn init_complete(&self) -> bool {
        *self.init_complete.lock().unwrap()
            || !self.bot_username.lock().unwrap().is_empty()
            || self.bot_id() != 0
    }
    #[setter]
    fn set_init_complete(&self, value: bool) {
        *self.init_complete.lock().unwrap() = value;
    }
    #[getter]
    fn bot(&self, py: Python<'_>) -> PyResult<Py<InlineBotProxy>> {
        Py::new(
            py,
            InlineBotProxy {
                forms: self.forms.clone(),
                bot_username: self.bot_username.lock().unwrap().clone(),
                bot_id: self.bot_id(),
            },
        )
    }
    #[getter]
    fn _bot(&self, py: Python<'_>) -> PyResult<Py<InlineBotProxy>> {
        self.bot(py)
    }
    #[getter]
    fn manager(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    #[getter]
    fn _units(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(py);
        for (k, v) in self.units.lock().unwrap().iter() {
            dict.set_item(k, v.clone_ref(py))?;
        }
        Ok(dict.into_any().unbind())
    }

    #[pyo3(signature = (*args, **kwargs))]
    fn form(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let unit = self.make_unit(py, "form", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn rich_form(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let unit = self.make_unit(py, "rich_form", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn gallery(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let unit = self.make_unit(py, "gallery", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn list(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let unit = self.make_unit(py, "list", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn query_gallery(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let unit = self.make_unit(py, "query_gallery", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn answer_guest(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let unit = self.make_unit(py, "answer_guest", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn screen(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        Ok(Py::new(py, Screen::default())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn show(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let unit = self.make_unit(py, "show", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (event=None, query=None, *args, **kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        event: Option<Py<PyAny>>,
        query: Option<String>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (event, query);
        let unit = self.make_unit(py, "inline_query", args, kwargs)?;
        Ok(AwaitableValue::new(py, unit.bind(py).clone())?.into_any())
    }

    #[pyo3(signature = (markup=None, custom_map=None, **kwargs))]
    fn generate_markup(
        &self,
        py: Python<'_>,
        markup: Option<Py<PyAny>>,
        custom_map: Option<Py<PyAny>>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = custom_map;
        let markup = match markup {
            Some(m) if !m.bind(py).is_none() => m,
            _ => match kwargs.and_then(|k| k.get_item("markup_obj").ok().flatten()) {
                Some(m) => m.unbind(),
                None => return Ok(py.None()),
            },
        };
        // generate_markup("unit_id") resolves the stored unit.
        let markup = if let Ok(unit_id) = markup.bind(py).extract::<String>() {
            match self.units.lock().unwrap().get(&unit_id) {
                Some(form) => form
                    .bind(py)
                    .cast::<PyDict>()
                    .ok()
                    .and_then(|d| d.get_item("buttons").ok().flatten())
                    .map(|b| b.unbind())
                    .unwrap_or(markup),
                None => markup,
            }
        } else {
            markup
        };
        let rows = normalize_rows(py, markup.bind(py).clone(), "markup", &self.units)?;
        if rows.bind(py).is_empty()? {
            return Ok(py.None());
        }
        let out = PyDict::new(py);
        out.set_item("inline_keyboard", rows)?;
        Ok(out.into_any().unbind())
    }

    #[pyo3(signature = (buttons=None, **_kwargs))]
    fn process_buttons(
        &self,
        py: Python<'_>,
        buttons: Option<Py<PyAny>>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let rows = match buttons {
            Some(buttons) if !buttons.bind(py).is_none() => {
                normalize_rows(py, buttons.bind(py).clone(), "process", &self.units)?
            }
            _ => PyList::empty(py).into_any().unbind(),
        };
        let markup_rows = Py::new(py, MarkupRows)?;
        if let Ok(rows) = rows.bind(py).cast::<PyList>() {
            for row in rows.iter() {
                markup_rows.bind(py).as_super().append(row)?;
            }
        }
        Ok(markup_rows.into_any())
    }

    fn sanitise_text(&self, text: String) -> String {
        sanitise_text_impl(&text)
    }
    fn sanitize_text(&self, text: String) -> String {
        sanitise_text_impl(&text)
    }

    #[pyo3(signature = (callback, total_pages, unit_id=None, current_page=None, **_kwargs))]
    fn build_pagination(
        &self,
        py: Python<'_>,
        callback: Py<PyAny>,
        total_pages: i64,
        unit_id: Option<String>,
        current_page: Option<i64>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let current = current_page.unwrap_or_else(|| {
            unit_id
                .as_ref()
                .and_then(|id| self.units.lock().unwrap().get(id).map(|v| v.clone_ref(py)))
                .and_then(|form| {
                    form.bind(py)
                        .cast::<PyDict>()
                        .ok()
                        .and_then(|d| d.get_item("current_index").ok().flatten())
                        .and_then(|v| v.extract::<i64>().ok())
                })
                .unwrap_or(0)
                + 1
        });
        let rows = PyList::empty(py);
        let mut row = PyList::empty(py);
        for number in 1..=total_pages.max(0) {
            let label = if number == current {
                format!("\u{b7} {number} \u{b7}")
            } else {
                number.to_string()
            };
            let button = PyDict::new(py);
            button.set_item("text", label)?;
            button.set_item("callback", callback.clone_ref(py))?;
            button.set_item("args", PyTuple::new(py, [number - 1])?)?;
            row.append(button)?;
            if row.len() >= 8 {
                rows.append(row)?;
                row = PyList::empty(py);
            }
        }
        if !row.is_empty() {
            rows.append(row)?;
        }
        Ok(rows.into_any().unbind())
    }

    #[pyo3(signature = (func, user=None, **kwargs))]
    fn check_inline_security(
        &self,
        py: Python<'_>,
        func: Py<PyAny>,
        user: Option<Py<PyAny>>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let user_id: i64 = match &user {
            Some(user) => {
                let user = user.bind(py);
                if let Ok(id) = user.extract::<i64>() {
                    id
                } else {
                    user.getattr("from_user")
                        .and_then(|fu| fu.getattr("id"))
                        .and_then(|id| id.extract::<i64>())
                        .or_else(|_| {
                            user.getattr("sender_id")
                                .and_then(|id| id.extract::<i64>())
                        })
                        .unwrap_or(0)
                }
            }
            None => kwargs
                .and_then(|k| k.get_item("user_id").ok().flatten())
                .and_then(|v| v.extract::<i64>().ok())
                .unwrap_or(0),
        };
        let outgoing = kwargs
            .and_then(|k| k.get_item("outgoing").ok().flatten())
            .and_then(|v| v.extract::<bool>().ok())
            .unwrap_or(false);
        let flags = func
            .bind(py)
            .getattr("_rcub_security")
            .ok()
            .and_then(|v| v.extract::<i64>().ok())
            .unwrap_or(0);
        let allowed = outgoing || flags == 0 || user_id != 0 && flags & 1 != 0 && outgoing;
        Ok(AwaitableValue::new(
            py,
            allowed.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }

    fn check_bot(&self, username: Option<String>) -> bool {
        match username {
            None => !self.bot_username.lock().unwrap().is_empty(),
            Some(username) => {
                username.trim_start_matches('@').to_lowercase()
                    == self
                        .bot_username
                        .lock()
                        .unwrap()
                        .trim_start_matches('@')
                        .to_lowercase()
            }
        }
    }

    #[pyo3(signature = (handler, *args, **kwargs))]
    fn register_bot_update_handler(
        &self,
        py: Python<'_>,
        handler: Py<PyAny>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Py<PyAny> {
        let _ = (args, kwargs);
        self.bot_handlers.lock().unwrap().push(handler.clone_ref(py));
        handler
    }

    #[pyo3(signature = (key, value=None, **_kwargs))]
    fn set_fsm_state(
        &self,
        py: Python<'_>,
        key: Py<PyAny>,
        value: Option<Py<PyAny>>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Py<PyAny> {
        let value = value.unwrap_or_else(|| py.None());
        let key = key
            .bind(py)
            .str()
            .map(|s| s.to_string())
            .unwrap_or_default();
        self.fsm.lock().unwrap().insert(key, value.clone_ref(py));
        value
    }
    #[pyo3(signature = (key, default=None))]
    fn get_fsm_state(
        &self,
        py: Python<'_>,
        key: Py<PyAny>,
        default: Option<Py<PyAny>>,
    ) -> Py<PyAny> {
        let key = key
            .bind(py)
            .str()
            .map(|s| s.to_string())
            .unwrap_or_default();
        self.fsm
            .lock()
            .unwrap()
            .get(&key)
            .map(|v| v.clone_ref(py))
            .unwrap_or_else(|| default.unwrap_or_else(|| py.None()))
    }
}

/// inline.bot namespace: records sends/edits for the kernel.
#[pyclass(module = "rcub_rust_compat", subclass)]
pub struct InlineBotProxy {
    forms: Arc<Mutex<Vec<String>>>,
    bot_username: String,
    bot_id: i64,
}

#[pymethods]
impl InlineBotProxy {
    #[getter]
    fn username(&self) -> String {
        self.bot_username.clone()
    }
    #[getter]
    fn id(&self) -> i64 {
        self.bot_id
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn send_message(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = kwargs;
        let text = args
            .iter()
            .find_map(|v| v.extract::<String>().ok())
            .unwrap_or_default();
        self.forms.lock().unwrap().push(format!("bot_send:{text}"));
        let message = Py::new(
            py,
            InlineMessage { text, ..Default::default() },
        )?;
        Ok(AwaitableValue::new(py, message.into_any().bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn edit_message(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = kwargs;
        let text = args
            .iter()
            .filter_map(|v| v.extract::<String>().ok())
            .last()
            .unwrap_or_default();
        self.forms.lock().unwrap().push(format!("bot_edit:{text}"));
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn edit_message_text(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.edit_message(py, args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn edit_message_reply_markup(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.edit_message(py, args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn send_file(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.send_message(py, args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn send_document(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.send_message(py, args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn send_photo(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.send_message(py, args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn send_animation(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.send_message(py, args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn delete_messages(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn get_me(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
}

/// process_buttons result: rows list with markup-dict access.
#[pyclass(module = "rcub_rust_compat", subclass, extends = PyList, name = "MarkupRows")]
pub struct MarkupRows;

#[pymethods]
impl MarkupRows {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(_args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> Self {
        Self
    }
    #[pyo3(signature = (key, default=None))]
    fn get(
        slf: Bound<'_, Self>,
        key: String,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        if key == "inline_keyboard" {
            let out = PyList::empty(py);
            for row in slf.as_super().iter() {
                out.append(row)?;
            }
            return Ok(out.into_any().unbind());
        }
        Ok(default.unwrap_or_else(|| py.None()))
    }
    fn keys(&self) -> Vec<&'static str> {
        vec!["inline_keyboard"]
    }
    fn items(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let rows = Self::get(slf, "inline_keyboard".into(), None)?;
        Ok(PyList::new(py, [("inline_keyboard", rows)])?
            .into_any()
            .unbind())
    }
}

/// inline.utils.InlineMarkupBuilder.
#[pyclass(module = "rcub_rust_compat", subclass)]
pub struct InlineMarkupBuilder {
    buttons: Vec<Vec<Py<PyAny>>>,
}

#[pymethods]
impl InlineMarkupBuilder {
    #[new]
    #[pyo3(signature = (buttons=None))]
    fn new(py: Python<'_>, buttons: Option<Bound<'_, PyAny>>) -> PyResult<Self> {
        let mut rows = Vec::new();
        if let Some(buttons) = buttons {
            if !buttons.is_none() {
                for row in buttons.try_iter()? {
                    let row = row?;
                    if row.cast::<PyList>().is_ok() || row.cast::<PyTuple>().is_ok() {
                        rows.push(
                            row.try_iter()?
                                .map(|b| b.map(|b| b.unbind()))
                                .collect::<PyResult<_>>()?,
                        );
                    } else {
                        rows.push(vec![row.unbind()]);
                    }
                }
            }
        }
        let _ = py;
        Ok(Self { buttons: rows })
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn add(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        if slf.borrow().buttons.is_empty() {
            slf.borrow_mut().buttons.push(Vec::new());
        }
        if let Ok(first) = args.get_item(0) {
            if let Ok(text) = first.extract::<String>() {
                let button = PyDict::new(py);
                button.set_item("text", text)?;
                let mut callback = kwargs
                    .and_then(|k| k.get_item("callback").ok().flatten())
                    .map(|v| v.unbind());
                if args.len() > 1 && callback.is_none() {
                    callback = Some(args.get_item(1)?.unbind());
                }
                if let Some(callback) = callback {
                    button.set_item("callback", callback)?;
                }
                if let Some(kwargs) = kwargs {
                    for (k, v) in kwargs.iter() {
                        let key: String = k.extract().unwrap_or_default();
                        if key != "callback" {
                            button.set_item(k, v)?;
                        }
                    }
                }
                let button = button.into_any().unbind();
                slf.borrow_mut().buttons.last_mut().unwrap().push(button);
                return Ok(slf.clone().into_any().unbind());
            }
        }
        for arg in args.iter() {
            let converted = convert_button(py, arg)?;
            slf.borrow_mut().buttons.last_mut().unwrap().push(converted);
        }
        Ok(slf.clone().into_any().unbind())
    }
    #[pyo3(signature = (*buttons))]
    fn row(
        slf: Bound<'_, Self>,
        buttons: &Bound<'_, PyTuple>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let mut row = Vec::new();
        for button in buttons.iter() {
            row.push(convert_button(py, button)?);
        }
        slf.borrow_mut().buttons.push(row);
        Ok(slf.clone().into_any().unbind())
    }
    fn build(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let out = PyList::empty(py);
        for row in &slf.borrow().buttons {
            if row.is_empty() {
                continue;
            }
            let py_row = PyList::empty(py);
            for button in row {
                py_row.append(button.clone_ref(py))?;
            }
            out.append(py_row)?;
        }
        Ok(out.into_any().unbind())
    }
    fn markup(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let rows = Self::build(slf)?;
        let out = PyDict::new(py);
        out.set_item("inline_keyboard", rows)?;
        Ok(out.into_any().unbind())
    }
    fn __call__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::build(slf)
    }
    fn __iter__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let rows = Self::build(slf.clone())?;
        Ok(rows
            .bind(slf.py())
            .call_method0("__iter__")?
            .unbind())
    }
    #[getter]
    fn rows(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::build(slf)
    }
    fn __repr__(&self) -> String {
        format!(
            "<InlineMarkupBuilder buttons={}>",
            self.buttons.iter().map(|r| r.len()).sum::<usize>()
        )
    }
}

/// Ataraxia inline Screen (screens.py surface, recorded).
#[pyclass(module = "rcub_rust_compat", subclass)]
#[derive(Default)]
pub struct Screen {
    pub text: String,
    pub buttons: Option<Py<PyAny>>,
}

#[pymethods]
impl Screen {
    #[new]
    #[pyo3(signature = (text=None, buttons=None, **_kwargs))]
    fn new(
        text: Option<String>,
        buttons: Option<Py<PyAny>>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self { text: text.unwrap_or_default(), buttons }
    }
    #[getter]
    fn text(&self) -> String {
        self.text.clone()
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn show(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
}

// ---------------------------------------------------------------------------
// Decorators: command / watcher / loop / tds / ratelimit / unrestricted
// ---------------------------------------------------------------------------

#[pyclass(module = "rcub_rust_compat")]
pub struct Decorator {
    kind: String,
    name: Option<String>,
}

#[pymethods]
impl Decorator {
    fn __call__(&self, py: Python<'_>, func: Py<PyAny>) -> PyResult<Py<PyAny>> {
        tag_function(py, &self.kind, self.name.as_deref(), func)
    }
}

fn tag_function(
    py: Python<'_>,
    kind: &str,
    name: Option<&str>,
    func: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let bound = func.bind(py);
    let attr = format!("_rcub_{kind}");
    match name {
        Some(n) => bound.setattr(attr.as_str(), n)?,
        None => bound.setattr(attr.as_str(), true)?,
    }
    Ok(func)
}

fn decorator_impl(
    py: Python<'_>,
    kind: &str,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    // Bare form: @loader.command
    if args.len() == 1 && kwargs.map(|k| k.is_empty()).unwrap_or(true) {
        let first = args.get_item(0)?;
        if first.is_callable() && !first.is_instance_of::<pyo3::types::PyString>() {
            return tag_function(py, kind, None, first.unbind());
        }
    }
    // Named form: @loader.command("name") / (alias="name")
    let mut name: Option<String> = None;
    if let Ok(first) = args.get_item(0) {
        name = first.extract::<String>().ok();
    }
    if name.is_none() {
        if let Some(kwargs) = kwargs {
            for key in ["alias", "name", "command"] {
                if let Ok(Some(v)) = kwargs.get_item(key) {
                    name = v.extract::<String>().ok();
                    if name.is_some() {
                        break;
                    }
                }
            }
        }
    }
    Ok(Py::new(
        py,
        Decorator {
            kind: kind.to_string(),
            name,
        },
    )?
    .into_any())
}

#[pyfunction]
#[pyo3(signature = (*args, **kwargs))]
fn command(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    decorator_impl(py, "command", args, kwargs)
}

#[pyfunction]
#[pyo3(signature = (*args, **kwargs))]
fn watcher(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    decorator_impl(py, "watcher", args, kwargs)
}

#[pyfunction]
#[pyo3(signature = (*args, **kwargs))]
fn loop_decorator(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    decorator_impl(py, "loop", args, kwargs)
}

#[pyfunction]
#[pyo3(signature = (*args, **kwargs))]
fn ratelimit(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    // Passthrough tag: rate limiting is enforced kernel-side.
    if args.len() == 1 {
        let first = args.get_item(0)?;
        if first.is_callable() && !first.is_instance_of::<pyo3::types::PyString>()
            && !first.is_instance_of::<pyo3::types::PyInt>()
        {
            return tag_function(py, "ratelimit", None, first.unbind());
        }
    }
    Ok(Py::new(
        py,
        Decorator {
            kind: "ratelimit".into(),
            name: None,
        },
    )?
    .into_any())
}

#[pyfunction]
#[pyo3(signature = (*args, **kwargs))]
fn unrestricted(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    decorator_impl(py, "unrestricted", args, kwargs)
}

/// Class decorator marking translated strings (`@loader.tds`).
#[pyfunction]
fn tds(py: Python<'_>, cls: Py<PyAny>) -> PyResult<Py<PyAny>> {
    cls.bind(py).setattr("_rcub_tds", true)?;
    Ok(cls)
}

// ---------------------------------------------------------------------------
// Module base class
// ---------------------------------------------------------------------------

#[pyclass(subclass, module = "rcub_rust_compat")]
pub struct Module {
    config: Option<Py<PyAny>>,
    db: Option<Py<PyAny>>,
    client: Option<Py<PyAny>>,
    inline: Py<InlineManager>,
}

#[pymethods]
impl Module {
    #[new]
    fn new(py: Python<'_>) -> PyResult<Self> {
        Ok(Self {
            config: None,
            db: None,
            client: None,
            inline: Py::new(py, InlineManager::default())?,
        })
    }
    #[getter]
    fn config(&self, py: Python<'_>) -> Py<PyAny> {
        self.config
            .as_ref()
            .map(|c| c.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[setter]
    fn set_config(&mut self, value: Py<PyAny>) {
        self.config = Some(value);
    }
    #[getter]
    fn db(&self, py: Python<'_>) -> Py<PyAny> {
        self.db
            .as_ref()
            .map(|c| c.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[setter]
    fn set_db(&mut self, value: Py<PyAny>) {
        self.db = Some(value);
    }
    #[getter]
    fn client(&self, py: Python<'_>) -> Py<PyAny> {
        self.client
            .as_ref()
            .map(|c| c.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[setter]
    fn set_client(&mut self, value: Py<PyAny>) {
        self.client = Some(value);
    }
    #[getter]
    fn _db(&self, py: Python<'_>) -> Py<PyAny> { self.db(py) }
    #[setter]
    fn set__db(&mut self, value: Py<PyAny>) { self.db = Some(value); }
    #[getter]
    fn _client(&self, py: Python<'_>) -> Py<PyAny> { self.client(py) }
    #[setter]
    fn set__client(&mut self, value: Py<PyAny>) { self.client = Some(value); }
    #[getter]
    fn inline(&self, py: Python<'_>) -> Py<InlineManager> {
        self.inline.clone_ref(py)
    }
    #[setter]
    fn set_inline(&mut self, py: Python<'_>, value: Py<PyAny>) -> PyResult<()> {
        self.inline = value.extract(py)?;
        Ok(())
    }
    #[getter]
    fn allmodules(&self, py: Python<'_>) -> PyResult<Py<AllModules>> {
        Py::new(py, AllModules::default())
    }
    #[getter]
    fn security(&self, py: Python<'_>) -> PyResult<Py<SecurityManager>> {
        Py::new(py, SecurityManager::default())
    }
    #[getter]
    fn register(&self, py: Python<'_>) -> PyResult<Py<Register>> {
        Py::new(py, Register::default())
    }
    #[getter]
    fn kernel(&self, py: Python<'_>) -> PyResult<Py<Register>> {
        Py::new(py, Register::default())
    }
    #[getter]
    fn log(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let logging = PyModule::import(py, "logging")?;
        Ok(logging.call_method1("getLogger", ("rcub.module",))?.unbind())
    }
    #[getter]
    fn logger(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.log(py)
    }
    fn get_prefix(&self) -> &'static str {
        "."
    }
    fn get_prefixes(&self) -> Vec<&'static str> {
        vec!["."]
    }
    #[pyo3(signature = (message, text, **kwargs))]
    fn reply(
        &self,
        py: Python<'_>,
        message: Py<PyAny>,
        text: String,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let msg = message.bind(py);
        let result = match kwargs {
            Some(kw) if !kw.is_empty() => msg.call_method("reply", (text,), Some(kw))?,
            _ => msg.call_method1("reply", (text,))?,
        };
        ensure_awaitable(py, result.unbind())
    }
    #[pyo3(signature = (key, default=None))]
    fn get(
        slf: PyRef<'_, Self>,
        key: String,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let db = slf.db.as_ref().map(|d| d.clone_ref(py));
        let owner = slf
            .into_pyobject(py)
            .ok()
            .and_then(|o| o.into_any().getattr("strings").ok())
            .and_then(|strings| strings.get_item("name").ok())
            .and_then(|n| n.extract::<String>().ok())
            .unwrap_or_else(|| "module".into());
        match &db {
            Some(db) => Ok(db
                .bind(py)
                .call_method1("get", (owner, key, default))?
                .unbind()),
            None => Ok(default.unwrap_or_else(|| py.None())),
        }
    }
    fn set(&self, py: Python<'_>, key: String, value: Py<PyAny>) -> PyResult<()> {
        if let Some(db) = &self.db {
            db.bind(py).call_method1("set", ("module", key, value))?;
        }
        Ok(())
    }
    fn lookup_module(&self, py: Python<'_>, _name: String) -> Py<PyAny> {
        py.None()
    }
    fn require_module(&self, py: Python<'_>, _name: String) -> Py<PyAny> {
        py.None()
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn animate(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    #[pyo3(signature = (key, default=None))]
    fn string(
        slf: PyRef<'_, Self>,
        key: &str,
        default: Option<String>,
    ) -> PyResult<String> {
        let py = slf.py();
        let obj = slf
            .into_pyobject(py)
            .map(|o| o.into_any())
            .unwrap_or_else(|_| py.None().bind(py).clone());
        let strings = obj
            .getattr("strings")
            .unwrap_or_else(|_| py.None().bind(py).clone());
        if let Ok(dict) = strings.cast::<PyDict>() {
            if let Ok(Some(v)) = dict.get_item(key) {
                return v.extract();
            }
            // strings = {"ru": {...}, "en": {...}} dialect
            for lang in ["ru", "en"] {
                if let Ok(Some(sub)) = dict.get_item(lang) {
                    if let Ok(sub) = sub.cast::<PyDict>() {
                        if let Ok(Some(v)) = sub.get_item(key) {
                            return v.extract();
                        }
                    }
                }
            }
        }
        Ok(default.unwrap_or_else(|| key.to_string()))
    }
    #[pyo3(signature = (key, **kwargs))]
    fn t(
        slf: PyRef<'_, Self>,
        key: &str,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<String> {
        let py = slf.py();
        let obj = slf
            .into_pyobject(py)
            .map(|o| o.into_any())
            .unwrap_or_else(|_| py.None().bind(py).clone());
        let strings = obj
            .getattr("strings")
            .unwrap_or_else(|_| py.None().bind(py).clone());
        let mut text = key.to_string();
        if let Ok(dict) = strings.cast::<PyDict>() {
            if let Ok(Some(v)) = dict.get_item(key) {
                text = v.extract().unwrap_or(text);
            } else {
                for lang in ["ru", "en"] {
                    if let Ok(Some(sub)) = dict.get_item(lang) {
                        if let Ok(sub) = sub.cast::<PyDict>() {
                            if let Ok(Some(v)) = sub.get_item(key) {
                                text = v.extract().unwrap_or(text);
                                break;
                            }
                        }
                    }
                }
            }
        }
        if let Some(kwargs) = kwargs {
            if !kwargs.is_empty() {
                if let Ok(formatted) =
                    text.clone().into_pyobject(py).unwrap().call_method("format", (), Some(kwargs))
                {
                    text = formatted.extract().unwrap_or(text);
                }
            }
        }
        Ok(text)
    }
    fn on_load(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    #[pyo3(signature = (_client=None, _db=None))]
    fn client_ready(
        &self,
        py: Python<'_>,
        _client: Option<Py<PyAny>>,
        _db: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    #[pyo3(signature = (message, text, **kwargs))]
    fn edit(
        &self,
        py: Python<'_>,
        message: Py<PyAny>,
        text: String,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let msg = message.bind(py);
        let result = match kwargs {
            Some(kw) if !kw.is_empty() => {
                msg.call_method("edit", (text,), Some(kw))?
            }
            _ => msg.call_method1("edit", (text,))?,
        };
        ensure_awaitable(py, result.unbind())
    }
    #[pyo3(signature = (message, text, **kwargs))]
    fn answer(
        &self,
        py: Python<'_>,
        message: Py<PyAny>,
        text: String,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        answer_impl(py, message, text, kwargs)
    }
}

// ---------------------------------------------------------------------------
// utils surface
// ---------------------------------------------------------------------------

fn message_text(message: &Bound<'_, PyAny>) -> String {
    for attr in ["raw_text", "text", "message"] {
        if let Ok(v) = message.getattr(attr) {
            if let Ok(s) = v.extract::<String>() {
                return s;
            }
        }
    }
    String::new()
}

#[pyfunction]
fn get_args_raw(message: Py<PyAny>, py: Python<'_>) -> String {
    let text = message_text(message.bind(py));
    match text.split_once(char::is_whitespace) {
        Some((_, rest)) => rest.trim_start().to_string(),
        None => String::new(),
    }
}

#[pyfunction]
fn get_args(message: Py<PyAny>, py: Python<'_>) -> Vec<String> {
    get_args_raw(message, py)
        .split_whitespace()
        .map(|s| s.to_string())
        .collect()
}

fn answer_impl(
    py: Python<'_>,
    message: Py<PyAny>,
    text: String,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let msg = message.bind(py);
    let outgoing = msg
        .getattr("outgoing")
        .and_then(|v| v.extract::<bool>())
        .unwrap_or(false);
    let method = if outgoing { "edit" } else { "reply" };
    let result = match kwargs {
        Some(kw) if !kw.is_empty() => msg.call_method(method, (text,), Some(kw))?,
        _ => msg.call_method1(method, (text,))?,
    };
    ensure_awaitable(py, result.unbind())
}

#[pyfunction]
#[pyo3(signature = (message, text, **kwargs))]
fn answer(
    py: Python<'_>,
    message: Py<PyAny>,
    text: String,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    answer_impl(py, message, text, kwargs)
}

#[pyfunction]
fn escape_html(text: String) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[pyfunction]
fn get_chat_id(py: Python<'_>, message: Py<PyAny>) -> Py<PyAny> {
    message
        .bind(py)
        .getattr("chat_id")
        .map(|v| v.unbind())
        .unwrap_or_else(|_| py.None())
}

#[pyfunction]
fn get_sender_id(py: Python<'_>, message: Py<PyAny>) -> Py<PyAny> {
    let msg = message.bind(py);
    for attr in ["sender_id", "from_id", "peer_id"] {
        if let Ok(v) = msg.getattr(attr) {
            if !v.is_none() {
                return v.unbind();
            }
        }
    }
    py.None()
}

#[pyfunction]
fn get_target(py: Python<'_>, message: Py<PyAny>) -> PyResult<Py<PyAny>> {
    // No reply/entity resolution without kernel: honest None,
    // modules handle it as "no target".
    let _ = message;
    Ok(AwaitableValue::none(py)?.into_any())
}
#[pyfunction]
fn get_user(py: Python<'_>, message: Py<PyAny>) -> PyResult<Py<PyAny>> {
    let _ = message;
    Ok(AwaitableValue::none(py)?.into_any())
}
#[pyfunction]
fn split_args(args: String) -> Vec<String> {
    args.split_whitespace().map(|s| s.to_string()).collect()
}
#[pyfunction]
fn get_display_name(py: Python<'_>, entity: Py<PyAny>) -> String {
    let e = entity.bind(py);
    for attr in ["first_name", "title", "username"] {
        if let Ok(v) = e.getattr(attr) {
            if let Ok(s) = v.extract::<String>() {
                if !s.is_empty() { return s; }
            }
        }
    }
    String::new()
}
#[pyfunction]
fn censor(text: String) -> String {
    // Mask long digit runs (phone-like) the way utils.censor does.
    let mut out = String::with_capacity(text.len());
    let mut run = 0usize;
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            run += 1;
            out.push(if run > 4 { 'x' } else { ch });
        } else {
            run = 0;
            out.push(ch);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// security surface
// ---------------------------------------------------------------------------

#[pyclass(module = "rcub_rust_compat")]
#[derive(Clone, Default)]
pub struct SecurityManager {
    pub owner_id: Option<i64>,
}

#[pymethods]
impl SecurityManager {
    #[new]
    fn new() -> Self {
        Self::default()
    }
    #[pyo3(signature = (message, flags=0))]
    fn check(&self, py: Python<'_>, message: Py<PyAny>, flags: i64) -> bool {
        let _ = flags;
        let msg = message.bind(py);
        let outgoing = msg
            .getattr("outgoing")
            .and_then(|v| v.extract::<bool>())
            .unwrap_or(false);
        if outgoing {
            return true;
        }
        match self.owner_id {
            Some(owner) => get_sender_id(py, message)
                .bind(py)
                .extract::<i64>()
                .map(|id| id == owner)
                .unwrap_or(false),
            None => false,
        }
    }
}

#[pyfunction]
#[pyo3(signature = (*args, **kwargs))]
fn security_decorator(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    decorator_impl(py, "security", args, kwargs)
}


/// Message object handed to module handlers when dispatching from
/// the kernel: edits/replies are recorded and returned to Rust,
/// which applies them through grammers. This is the bridge
/// between the Rust compat dispatch and the real client.
#[pyclass(module = "rcub_rust_compat")]
pub struct MessageProxy {
    #[pyo3(get, set)]
    pub raw_text: String,
    #[pyo3(get, set)]
    pub outgoing: bool,
    #[pyo3(get, set)]
    pub chat_id: i64,
    #[pyo3(get, set)]
    pub sender_id: i64,
    #[pyo3(get, set)]
    pub id: i64,
    pub edits: Arc<Mutex<Vec<String>>>,
    pub replies: Arc<Mutex<Vec<String>>>,
    pub deleted: Arc<Mutex<bool>>,
}

#[pymethods]
impl MessageProxy {
    #[new]
    #[pyo3(signature = (text=None, chat_id=0, sender_id=0, id=0, outgoing=true))]
    fn new(text: Option<String>, chat_id: i64, sender_id: i64, id: i64, outgoing: bool) -> Self {
        Self {
            raw_text: text.unwrap_or_default(),
            outgoing,
            chat_id,
            sender_id,
            id,
            edits: Arc::new(Mutex::new(Vec::new())),
            replies: Arc::new(Mutex::new(Vec::new())),
            deleted: Arc::new(Mutex::new(false)),
        }
    }
    #[getter]
    fn text(&self) -> String { self.raw_text.clone() }
    #[pyo3(signature = (text, **_kwargs))]
    fn edit(&self, py: Python<'_>, text: String, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        self.edits.lock().unwrap().push(text);
        Ok(AwaitableValue::new(py, true.into_pyobject(py)?.to_owned().into_any())?.into_any())
    }
    #[pyo3(signature = (text, **_kwargs))]
    fn reply(&self, py: Python<'_>, text: String, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        self.replies.lock().unwrap().push(text);
        Ok(AwaitableValue::new(py, true.into_pyobject(py)?.to_owned().into_any())?.into_any())
    }
    #[pyo3(signature = (text, **_kwargs))]
    fn respond(&self, py: Python<'_>, text: String, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        self.reply(py, text, _kwargs)
    }
    fn delete(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        *self.deleted.lock().unwrap() = true;
        Ok(AwaitableValue::new(py, true.into_pyobject(py)?.to_owned().into_any())?.into_any())
    }
    fn get_reply_message(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    fn get_chat(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    fn get_sender(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
}

// ---------------------------------------------------------------------------
// Module registry / loading / dispatch
// ---------------------------------------------------------------------------

pub struct LoadedModule {
    pub name: String,
    pub instance: Py<PyAny>,
    pub commands: Vec<String>,
    pub watchers: Vec<String>,
}

#[derive(Default)]
pub struct RustCompat {
    pub modules: Vec<LoadedModule>,
    commands: HashMap<String, (Py<PyAny>, String)>,
    watchers: Vec<(Py<PyAny>, String)>,
    pub db: Database,
    pub inline: InlineManager,
}

impl RustCompat {
    pub fn new() -> Self {
        Self::default()
    }

    /// Exec module source as `rcub_modules.<name>` so relative
    /// imports (`from .. import loader, utils`) resolve to the Rust
    /// compat surface, instantiate Module subclasses, collect
    /// commands (`@loader.command` tags and `*cmd` convention) and
    /// watchers.
    pub fn load_source(&mut self, name: &str, source: &str) -> Result<Vec<String>, String> {
        Python::attach(|py| {
            register_modules(py).map_err(|e| e.to_string())?;
            let sys = PyModule::import(py, "sys").map_err(|e| e.to_string())?;
            let modules = sys.getattr("modules").map_err(|e| e.to_string())?;
            let full_name = format!("rcub_modules.loaded.{name}");
            let module = PyModule::new(py, &full_name).map_err(|e| e.to_string())?;
            module
                .setattr("__package__", "rcub_modules.loaded")
                .map_err(|e| e.to_string())?;
            modules
                .set_item(&full_name, &module)
                .map_err(|e| e.to_string())?;
            if modules
                .get_item("rcub_modules.loaded")
                .map(|v| v.is_none())
                .unwrap_or(true)
            {
                let loaded_pkg = make_module(py, "rcub_modules.loaded")
                    .map_err(|e| e.to_string())?;
                loaded_pkg
                    .setattr("__path__", PyList::empty(py))
                    .map_err(|e| e.to_string())?;
                modules
                    .set_item("rcub_modules.loaded", loaded_pkg)
                    .map_err(|e| e.to_string())?;
            }
            // Legacy modules carry coding cookies CPython no
            // longer knows (future_fstrings); strip them.
            let cleaned: String = source
                .lines()
                .enumerate()
                .map(|(i, line)| {
                    if i < 2 && line.contains("coding:") || i < 2 && line.contains("coding=") {
                        ""
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let code = std::ffi::CString::new(cleaned).map_err(|e| e.to_string())?;
            py.run(code.as_c_str(), Some(&module.dict()), None)
                .map_err(|e| {
                    let tb = PyModule::import(py, "traceback")
                        .and_then(|m| {
                            m.call_method1(
                                "format_exception",
                                (e.get_type(py), e.value(py), e.traceback(py)),
                            )
                        })
                        .and_then(|lines| lines.extract::<Vec<String>>())
                        .map(|lines| lines.concat())
                        .unwrap_or_else(|_| e.to_string());
                    format!("load {name}: {tb}")
                })?;

            let module_type = py
                .get_type::<Module>()
                .into_any()
                .unbind();
            let mut found_commands = Vec::new();
            for (attr_name, obj) in module.dict().iter() {
                let Ok(attr_name) = attr_name.extract::<String>() else {
                    continue;
                };
                if attr_name.starts_with('_') {
                    continue;
                }
                let is_subclass = obj
                    .getattr("__mro__")
                    .map(|mro| {
                        mro.try_iter()
                            .map(|mut it| {
                                it.any(|c| {
                                    c.map(|c| c.is(module_type.bind(py)))
                                        .unwrap_or(false)
                                })
                            })
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !is_subclass || obj.is(module_type.bind(py)) {
                    continue;
                }
                let instance = obj.call0().map_err(|e| {
                    format!("instantiate {attr_name}: {e}")
                })?;
                // Wire db/inline from the registry when the module
                // did not set its own.
                let db_obj = Py::new(py, self.db.clone())
                    .map_err(|e| e.to_string())?;
                let _ = instance.setattr("db", db_obj);
                let inline_obj = Py::new(py, self.inline.clone())
                    .map_err(|e| e.to_string())?;
                let _ = instance.setattr("inline", inline_obj);
                let client_obj = Py::new(py, ClientProxy::default())
                    .map_err(|e| e.to_string())?;
                let _ = instance.setattr("client", client_obj);
                let client_obj2 = Py::new(py, ClientProxy::default())
                    .map_err(|e| e.to_string())?;
                let _ = instance.setattr("bot_client", client_obj2);
                // Ethene declarative config: `config: Settings`
                // annotation where Settings(Config) carries
                // Option(...) class attributes.
                let has_config = instance
                    .getattr("config")
                    .map(|c| !c.is_none())
                    .unwrap_or(false);
                if !has_config {
                    if let Ok(annotations) = obj.getattr("__annotations__") {
                        if let Ok(settings_cls) = annotations.get_item("config") {
                            let mut values = Vec::new();
                            if let Ok(dir) = settings_cls.dir() {
                                for item in dir.iter() {
                                    let Ok(attr) = item.extract::<String>() else {
                                        continue;
                                    };
                                    if attr.starts_with('_') {
                                        continue;
                                    }
                                    if let Ok(value) = settings_cls.getattr(&attr) {
                                        if let Ok(cv) =
                                            value.extract::<Py<ConfigValue>>()
                                        {
                                            cv.bind(py).borrow_mut().option =
                                                attr.clone();
                                            values.push((attr, cv));
                                        }
                                    }
                                }
                            }
                            if !values.is_empty() {
                                let config = Py::new(
                                    py,
                                    ModuleConfig {
                                        values,
                                        overrides: HashMap::new(),
                                    },
                                )
                                .map_err(|e| e.to_string())?;
                                let _ = instance.setattr("config", config);
                            }
                        }
                    }
                }

                let mut commands = Vec::new();
                let mut watchers = Vec::new();
                let dir = instance.dir().map_err(|e| e.to_string())?;
                for item in dir.iter() {
                    let Ok(method_name) = item.extract::<String>() else {
                        continue;
                    };
                    if method_name.starts_with('_') {
                        continue;
                    }
                    let Ok(method) = instance.getattr(&method_name) else {
                        continue;
                    };
                    if !method.is_callable() {
                        continue;
                    }
                    if let Ok(tag) = method.getattr("_rcub_command") {
                        let cmd = tag
                            .extract::<String>()
                            .unwrap_or_else(|_| strip_cmd_suffix(&method_name));
                        commands.push((cmd, method_name.clone()));
                    } else if method_name.ends_with("cmd") && method_name.len() > 3 {
                        commands.push((
                            strip_cmd_suffix(&method_name),
                            method_name.clone(),
                        ));
                    }
                    if method.hasattr("_rcub_watcher").unwrap_or(false) {
                        watchers.push(method_name.clone());
                    }
                }
                for (cmd, method_name) in &commands {
                    self.commands.insert(
                        cmd.clone(),
                        (instance.clone().unbind(), method_name.clone()),
                    );
                    // Alias-tagged commands also answer to the
                    // method name (tagwatcher with alias="tw").
                    let base = strip_cmd_suffix(method_name);
                    if &base != cmd {
                        self.commands.entry(base).or_insert_with(|| {
                            (instance.clone().unbind(), method_name.clone())
                        });
                    }
                }
                let commands: Vec<String> =
                    commands.into_iter().map(|(cmd, _)| cmd).collect();
                for w in &watchers {
                    self.watchers
                        .push((instance.clone().unbind(), w.clone()));
                }
                found_commands.extend(commands.clone());
                self.modules.push(LoadedModule {
                    name: attr_name,
                    instance: instance.unbind(),
                    commands,
                    watchers,
                });
            }
            Ok(found_commands)
        })
    }

    pub fn load_file(&mut self, path: &std::path::Path) -> Result<Vec<String>, String> {
        let source = std::fs::read_to_string(path)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("module")
            .to_string();
        self.load_source(&name, &source)
    }

    pub fn command_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.commands.keys().cloned().collect();
        names.sort();
        names
    }

    /// Dispatch a command to the loaded module method, driving the
    /// coroutine to completion on a fresh asyncio loop.
    pub fn dispatch(&self, command: &str, message: Py<PyAny>) -> Result<(), String> {
        let (instance, method_name) = self
            .commands
            .get(command)
            .ok_or_else(|| format!("unknown command {command}"))?;
        Python::attach(|py| {
            let method = instance
                .bind(py)
                .getattr(method_name.as_str())
                .map_err(|e| e.to_string())?;
            let text = message_text(message.bind(py));
            let args = text
                .split_once(char::is_whitespace)
                .map(|(_, rest)| rest.trim_start().to_string())
                .unwrap_or_default();
            let arity = PyModule::import(py, "inspect")
                .and_then(|inspect| inspect.call_method1("signature", (&method,)))
                .and_then(|sig| sig.getattr("parameters"))
                .and_then(|params| params.len())
                .unwrap_or(1);
            let result = if arity >= 2 {
                method.call1((message.bind(py), args))
            } else {
                method.call1((message.bind(py),))
            }
            .map_err(|e| format!("dispatch {command}: {e}"))?;
            run_coroutine(py, result).map_err(|e| format!("dispatch {command}: {e}"))
        })
    }
}

impl RustCompat {
    /// Kernel-facing dispatch: build a MessageProxy, run the
    /// handler, return recorded edits/replies for grammers.
    pub fn dispatch_text(
        &self,
        command: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
    ) -> Result<(Vec<String>, Vec<String>, bool), String> {
        Python::attach(|py| {
            let proxy = Py::new(
                py,
                MessageProxy::new(
                    Some(text.to_string()),
                    chat_id,
                    sender_id,
                    message_id,
                    true,
                ),
            )
            .map_err(|e| e.to_string())?;
            let (edits, replies, deleted) = {
                let bound = proxy.bind(py);
                let borrowed = bound.borrow();
                (
                    borrowed.edits.clone(),
                    borrowed.replies.clone(),
                    borrowed.deleted.clone(),
                )
            };
            self.dispatch(command, proxy.into_any())?;
            let edits_out = edits.lock().unwrap().clone();
            let replies_out = replies.lock().unwrap().clone();
            let deleted_out = *deleted.lock().unwrap();
            Ok((edits_out, replies_out, deleted_out))
        })
    }

    /// Load every .py module in a directory (kernel modules_loaded).
    pub fn load_dir(
        &mut self,
        dir: &std::path::Path,
    ) -> Vec<(String, Result<Vec<String>, String>)> {
        let mut results = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut paths: Vec<_> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().map(|x| x == "py").unwrap_or(false))
                .collect();
            paths.sort();
            for path in paths {
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("module")
                    .to_string();
                results.push((name, self.load_file(&path)));
            }
        }
        results
    }
}


impl RustCompat {
    pub fn watcher_count(&self) -> usize { self.watchers.len() }
    pub fn module_names(&self) -> Vec<String> {
        self.modules.iter().map(|m| m.name.clone()).collect()
    }
    /// Drain recorded inline forms as (kind, text, buttons-json-string).
    pub fn drain_forms(&self) -> Vec<(String, String, String)> {
        let forms: Vec<String> = std::mem::take(&mut *self.inline.forms.lock().unwrap());
        Python::attach(|py| {
            let units = self.inline.units.lock().unwrap();
            forms.iter().map(|f| {
                let (kind, text) = f.split_once(':').unwrap_or(("form", f.as_str()));
                // find unit with matching kind/text for buttons
                let mut buttons = "[]".to_string();
                for (_id, unit) in units.iter() {
                    let bound = unit.bind(py);
                    if let Ok(dict) = bound.cast::<PyDict>() {
                        let k = dict.get_item("kind").ok().flatten()
                            .and_then(|v| v.extract::<String>().ok()).unwrap_or_default();
                        let t = dict.get_item("text").ok().flatten()
                            .and_then(|v| v.extract::<String>().ok()).unwrap_or_default();
                        if k == kind && t == text {
                            if let Ok(Some(rows)) = dict.get_item("buttons") {
                                if let Ok(json) = PyModule::import(py, "json")
                                    .and_then(|m| m.call_method1("dumps", (rows,)))
                                    .and_then(|v| v.extract::<String>()) {
                                    buttons = json;
                                }
                            }
                        }
                    }
                }
                (kind.to_string(), text.to_string(), buttons)
            }).collect()
        })
    }
    pub fn dispatch_watchers_text(&self, text: &str, chat_id: i64, sender_id: i64, message_id: i64, outgoing: bool)
        -> Result<(Vec<String>, Vec<String>), String> {
        Python::attach(|py| {
            let proxy = Py::new(py, MessageProxy::new(Some(text.to_string()), chat_id, sender_id, message_id, outgoing))
                .map_err(|e| e.to_string())?;
            let (edits, replies) = { let b = proxy.bind(py); let br = b.borrow(); (br.edits.clone(), br.replies.clone()) };
            for (instance, method_name) in &self.watchers {
                let method = instance.bind(py).getattr(method_name.as_str()).map_err(|e| e.to_string())?;
                let result = method.call1((proxy.bind(py),)).map_err(|e| e.to_string())?;
                run_coroutine(py, result).map_err(|e| e.to_string())?;
            }
            let edits_out = edits.lock().unwrap().clone();
            let replies_out = replies.lock().unwrap().clone();
            Ok((edits_out, replies_out))
        })
    }
    /// Event handlers: methods tagged is_event_handler /
    /// _rcub_event / _event_builder, plus watcher-style
    /// on_<event> methods. Returns recorded edits/replies.
    pub fn dispatch_event(
        &self,
        event_type: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        Python::attach(|py| {
            let proxy = Py::new(
                py,
                MessageProxy::new(
                    Some(text.to_string()),
                    chat_id,
                    sender_id,
                    message_id,
                    false,
                ),
            )
            .map_err(|e| e.to_string())?;
            let (edits, replies) = {
                let b = proxy.bind(py);
                let br = b.borrow();
                (br.edits.clone(), br.replies.clone())
            };
            let wanted = event_type.to_ascii_lowercase();
            for module in &self.modules {
                let instance = module.instance.bind(py);
                let Ok(dir) = instance.dir() else { continue };
                for item in dir.iter() {
                    let Ok(name) = item.extract::<String>() else {
                        continue;
                    };
                    let Ok(method) = instance.getattr(&name) else {
                        continue;
                    };
                    if !method.is_callable() {
                        continue;
                    }
                    let tagged = method
                        .hasattr("is_event_handler")
                        .unwrap_or(false)
                        || method.hasattr("_rcub_event").unwrap_or(false)
                        || method.hasattr("_event_builder").unwrap_or(false)
                        || name == format!("on_{wanted}")
                        || name == format!("{wanted}_handler");
                    if !tagged {
                        continue;
                    }
                    if let Ok(result) = method.call1((proxy.bind(py),)) {
                        let _ = run_coroutine(py, result);
                    }
                }
            }
            let edits_out = edits.lock().unwrap().clone();
            let replies_out = replies.lock().unwrap().clone();
            Ok((edits_out, replies_out))
        })
    }

    /// Inline handlers: methods tagged _rcub_inline_handler /
    /// *_inline_handler. Returns (edits, replies) recorded.
    pub fn run_inline(
        &self,
        query: &str,
        chat_id: i64,
        sender_id: i64,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        Python::attach(|py| {
            let proxy = Py::new(
                py,
                MessageProxy::new(
                    Some(query.to_string()),
                    chat_id,
                    sender_id,
                    0,
                    false,
                ),
            )
            .map_err(|e| e.to_string())?;
            let (edits, replies) = {
                let b = proxy.bind(py);
                let br = b.borrow();
                (br.edits.clone(), br.replies.clone())
            };
            for module in &self.modules {
                let instance = module.instance.bind(py);
                let Ok(dir) = instance.dir() else { continue };
                for item in dir.iter() {
                    let Ok(name) = item.extract::<String>() else {
                        continue;
                    };
                    if !name.ends_with("_inline_handler")
                        && name != "inline_handler"
                    {
                        continue;
                    }
                    let Ok(method) = instance.getattr(&name) else {
                        continue;
                    };
                    if let Ok(result) =
                        method.call1((proxy.bind(py),))
                    {
                        let _ = run_coroutine(py, result);
                    }
                }
            }
            let edits_out = edits.lock().unwrap().clone();
            let replies_out = replies.lock().unwrap().clone();
            Ok((edits_out, replies_out))
        })
    }

    /// Chosen inline result: reuse callback registry by token
    /// when present, else inline handlers with typed text.
    pub fn run_chosen(
        &self,
        token: &str,
        typed_text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        if !token.is_empty()
            && self.inline.units.lock().unwrap().contains_key(token)
        {
            return self.run_callback(token, chat_id, sender_id, message_id);
        }
        self.run_inline(typed_text, chat_id, sender_id)
    }

    /// Evaluator: run code with client/kernel/me/r/m locals,
    /// top-level await via asyncio wrap, return formatted
    /// stdout + result like the sidecar eval output.
    pub fn eval_code(
        &self,
        code: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
    ) -> Result<String, String> {
        Python::attach(|py| {
            let proxy = Py::new(
                py,
                MessageProxy::new(
                    Some(code.to_string()),
                    chat_id,
                    sender_id,
                    message_id,
                    true,
                ),
            )
            .map_err(|e| e.to_string())?;
            let client = Py::new(py, ClientProxy::default())
                .map_err(|e| e.to_string())?;
            let kernel = Py::new(py, KernelProxy::new(py).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let locals = PyDict::new(py);
            let _ = locals.set_item("client", client.bind(py));
            let _ = locals.set_item("c", client.bind(py));
            let _ = locals.set_item("kernel", kernel.bind(py));
            let _ = locals.set_item("k", kernel.bind(py));
            let _ = locals.set_item("m", proxy.bind(py));
            let _ = locals.set_item("event", proxy.bind(py));
            let _ = locals.set_item("message", proxy.bind(py));
            let _ = locals.set_item("r", py.None());
            let builtins = PyModule::import(py, "builtins")
                .map_err(|e| e.to_string())?;
            let _ = locals.set_item("__builtins__", builtins);
            // Wrap in async def for top-level await/return.
            let indented: String = code
                .lines()
                .map(|line| format!("    {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            let wrapped = format!(
                "async def __rcub_eval__():\n{indented}\n"
            );
            let wrapped_c = std::ffi::CString::new(wrapped)
                .map_err(|e| e.to_string())?;
            py.run(wrapped_c.as_c_str(), Some(&locals), None)
                .map_err(|e| format!("eval: {e}"))?;
            let func = locals
                .get_item("__rcub_eval__")
                .map_err(|e| e.to_string())?
                .ok_or("eval: no function")?;
            let coro = func.call0().map_err(|e| format!("eval: {e}"))?;
            let asyncio = PyModule::import(py, "asyncio")
                .map_err(|e| e.to_string())?;
            let loop_obj = asyncio
                .call_method0("new_event_loop")
                .map_err(|e| e.to_string())?;
            let _ = asyncio.call_method1("set_event_loop", (&loop_obj,));
            let outcome =
                loop_obj.call_method1("run_until_complete", (&coro,));
            let _ = loop_obj.call_method0("close");
            match outcome {
                Ok(value) => {
                    if value.is_none() {
                        Ok(String::new())
                    } else {
                        Ok(value
                            .repr()
                            .map(|r| r.to_string())
                            .unwrap_or_else(|_| value.to_string()))
                    }
                }
                Err(e) => Ok(format!("{e}")),
            }
        })
    }

    /// .atx install from a local path into modules_dir.
    pub fn atx_install_path(
        &self,
        path: &str,
        modules_dir: &std::path::Path,
    ) -> Result<serde_json::Value, String> {
        let data = std::fs::read(path)
            .map_err(|e| format!("atx_install read {path}: {e}"))?;
        Python::attach(|py| {
            let meta = atx_install(
                py,
                data,
                Some(modules_dir.to_string_lossy().to_string()),
            )
            .map_err(|e| e.to_string())?;
            Ok(serde_json::json!({
                "ok": true, "id": meta.id, "name": meta.name,
                "version": meta.version, "author": meta.author,
            }))
        })
    }

    pub fn run_callback(&self, token: &str, chat_id: i64, sender_id: i64, message_id: i64)
        -> Result<(Vec<String>, Vec<String>), String> {
        Python::attach(|py| {
            let callback = self.inline.units.lock().unwrap().get(token)
                .map(|c| c.clone_ref(py))
                .ok_or_else(|| format!("unknown callback token {token}"))?;
            let call = Py::new(py, InlineCall::default()).map_err(|e| e.to_string())?;
            let _ = call.bind(py).setattr("chat_id", chat_id);
            let _ = call.bind(py).setattr("sender_id", sender_id);
            let _ = call.bind(py).setattr("message_id", message_id);
            let _ = call.bind(py).setattr("data", token);
            let result = callback.bind(py).call1((call.bind(py),))
                .or_else(|_| callback.bind(py).call0())
                .map_err(|e| e.to_string())?;
            run_coroutine(py, result).map_err(|e| e.to_string())?;
            Ok((Vec::new(), Vec::new()))
        })
    }
}

fn strip_cmd_suffix(name: &str) -> String {
    name.strip_suffix("cmd").unwrap_or(name).to_string()
}

fn run_coroutine(py: Python<'_>, result: Bound<'_, PyAny>) -> PyResult<()> {
    if !result.hasattr("__await__")? {
        return Ok(());
    }
    let asyncio = PyModule::import(py, "asyncio")?;
    let loop_obj = asyncio.call_method0("new_event_loop")?;
    let _ = asyncio.call_method1("set_event_loop", (&loop_obj,));
    let outcome = loop_obj.call_method1("run_until_complete", (&result,));
    let _ = loop_obj.call_method0("close");
    outcome.map(|_| ())
}

// ---------------------------------------------------------------------------
// sys.modules registration: every framework's import paths point at
// the same Rust classes.
// ---------------------------------------------------------------------------

fn make_module<'py>(
    py: Python<'py>,
    name: &str,
) -> PyResult<Bound<'py, PyModule>> {
    let module = PyModule::new(py, name)?;
    module.setattr("__package__", name.rsplit_once('.').map(|(p, _)| p).unwrap_or(""))?;
    Ok(module)
}

fn fill_loader(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<Module>()?;
    module.add("ModuleBase", py.get_type::<Module>())?;
    module.add_class::<ModuleConfig>()?;
    module.add_class::<ConfigValue>()?;
    module.add_class::<Database>()?;
    module.add_class::<InlineManager>()?;
    module.add_function(wrap_pyfunction!(command, module)?)?;
    module.add_function(wrap_pyfunction!(watcher, module)?)?;
    module.add_function(wrap_pyfunction!(loop_decorator, module)?)?;
    module.add("loop", module.getattr("loop_decorator")?)?;
    module.add_function(wrap_pyfunction!(ratelimit, module)?)?;
    module.add_function(wrap_pyfunction!(unrestricted, module)?)?;
    module.add_function(wrap_pyfunction!(tds, module)?)?;
    // validators submodule
    let validators = make_module(py, "validators")?;
    fill_validators(&validators)?;
    module.add("validators", validators)?;
    module.add("Library", py.get_type::<Module>())?;
    module.add_class::<ConfigCategory>()?;
    module.add_class::<InlineMessage>()?;
    module.add_class::<InlineCall>()?;
    module.add_class::<AllModules>()?;
    module.add("Modules", py.get_type::<AllModules>())?;
    module.add_class::<Strings>()?;
    module.add_class::<Translator>()?;
    module.add_class::<Register>()?;
    module.add("LoadError", py.get_type::<LoadError>())?;
    module.add("CoreOverwriteError", py.get_type::<CoreOverwriteError>())?;
    module.add("CoreUnloadError", py.get_type::<CoreUnloadError>())?;
    module.add("SelfUnload", py.get_type::<SelfUnload>())?;
    module.add("SelfSuspend", py.get_type::<SelfSuspend>())?;
    module.add("StopLoop", py.get_type::<StopLoop>())?;
    module.add_function(wrap_pyfunction!(inline_handler, module)?)?;
    module.add_function(wrap_pyfunction!(callback_handler, module)?)?;
    module.add_function(wrap_pyfunction!(guest_command, module)?)?;
    module.add_function(wrap_pyfunction!(bot_command, module)?)?;
    module.add_function(wrap_pyfunction!(raw_handler, module)?)?;
    module.add_function(wrap_pyfunction!(tag_decorator, module)?)?;
    module.add("tag", module.getattr("tag_decorator")?)?;
    module.add_function(wrap_pyfunction!(on_decorator, module)?)?;
    module.add("on", module.getattr("on_decorator")?)?;
    module.add_function(wrap_pyfunction!(debug_method, module)?)?;
    module.add_function(wrap_pyfunction!(placeholder_decorator, module)?)?;
    module.add("placeholder", module.getattr("placeholder_decorator")?)?;
    module.add_function(wrap_pyfunction!(need_update_decorator, module)?)?;
    module.add("need_update", module.getattr("need_update_decorator")?)?;
    for (name, func) in [
        ("owner", "owner_decorator"),
        ("sudo", "sudo_decorator"),
        ("support", "support_decorator"),
        ("pm", "pm_decorator"),
        ("inline_everyone", "inline_everyone_decorator"),
    ] {
        let _ = func;
        let _ = name;
    }
    module.add_function(wrap_pyfunction!(owner_decorator, module)?)?;
    module.add("owner", module.getattr("owner_decorator")?)?;
    module.add_function(wrap_pyfunction!(sudo_decorator, module)?)?;
    module.add("sudo", module.getattr("sudo_decorator")?)?;
    module.add_function(wrap_pyfunction!(support_decorator, module)?)?;
    module.add("support", module.getattr("support_decorator")?)?;
    module.add_function(wrap_pyfunction!(pm_decorator, module)?)?;
    module.add("pm", module.getattr("pm_decorator")?)?;
    module.add_function(wrap_pyfunction!(inline_everyone_decorator, module)?)?;
    module.add("inline_everyone", module.getattr("inline_everyone_decorator")?)?;
    module.add("VALID_PIP_PACKAGES", PyList::empty(py))?;
    module.add("BASE_DIR", ".")?;
    module.add("LOADED_MODULES_DIR", "modules_loaded")?;
    // security submodule surface on loader too
    let security = make_module(py, "security")?;
    fill_security(&security)?;
    module.add("security", security)?;
    Ok(())
}

fn fill_validators(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<Boolean>()?;
    module.add_class::<ValidatorString>()?;
    module.add_class::<Secret>()?;
    module.add_class::<Link>()?;
    module.add_class::<Integer>()?;
    module.add_class::<Float>()?;
    module.add_class::<Choice>()?;
    module.add_class::<Series>()?;
    module.add_class::<MultiChoice>()?;
    module.add_class::<Union>()?;
    module.add_class::<RegExp>()?;
    module.add_class::<Hidden>()?;
    module.add_class::<TelegramID>()?;
    module.add_class::<EntityLike>()?;
    module.add_class::<NoneType>()?;
    module.add_class::<Emoji>()?;
    module.add_class::<Placeholders>()?;
    module.add_class::<Validator>()?;
    module.add("ValidationError", py.get_type::<ValidationError>())?;
    Ok(())
}

#[pyfunction]
fn chunks(py: Python<'_>, items: &Bound<'_, PyAny>, size: usize) -> PyResult<Py<PyAny>> {
    let list = PyModule::import(py, "builtins")?
        .getattr("list")?
        .call1((items,))?;
    let list = list.cast::<PyList>()?;
    let out = PyList::empty(py);
    let size = size.max(1);
    let mut index = 0;
    while index < list.len() {
        let end = (index + size).min(list.len());
        out.append(list.get_slice(index, end))?;
        index = end;
    }
    Ok(out.into_any().unbind())
}

fn fill_utils(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(get_args_raw, module)?)?;
    module.add_function(wrap_pyfunction!(get_args, module)?)?;
    module.add_function(wrap_pyfunction!(answer, module)?)?;
    module.add_function(wrap_pyfunction!(escape_html, module)?)?;
    module.add_function(wrap_pyfunction!(get_chat_id, module)?)?;
    module.add_function(wrap_pyfunction!(get_sender_id, module)?)?;
    module.add_function(wrap_pyfunction!(censor, module)?)?;
    module.add_function(wrap_pyfunction!(get_args_split_by, module)?)?;
    module.add_function(wrap_pyfunction!(escape_quotes, module)?)?;
    module.add_function(wrap_pyfunction!(remove_html, module)?)?;
    module.add("escape_non_html", module.getattr("escape_html")?)?;
    module.add("sanitize_text", module.getattr("remove_html")?)?;
    module.add_function(wrap_pyfunction!(smart_split, module)?)?;
    module.add_function(wrap_pyfunction!(check_url, module)?)?;
    module.add_function(wrap_pyfunction!(get_prefix, module)?)?;
    module.add("get_prefixes", module.getattr("get_prefix")?)?;
    module.add_function(wrap_pyfunction!(formatted_uptime, module)?)?;
    module.add("uptime", module.getattr("formatted_uptime")?)?;
    module.add("get_entity_id", module.getattr("get_sender_id")?)?;
    module.add_function(wrap_pyfunction!(get_target, module)?)?;
    module.add_function(wrap_pyfunction!(get_user, module)?)?;
    module.add_function(wrap_pyfunction!(split_args, module)?)?;
    module.add_function(wrap_pyfunction!(get_display_name, module)?)?;
    module.add_function(wrap_pyfunction!(chunks, module)?)?;
    Ok(())
}

fn fill_security(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<SecurityManager>()?;
    module.add("SecurityChecker", py.get_type::<SecurityManager>())?;
    module.add_function(wrap_pyfunction!(security_decorator, module)?)?;
    module.add("security", module.getattr("security_decorator")?)?;
    // Hikka/FTG permission flags
    for (name, value) in [
        ("OWNER", 1i64 << 0),
        ("SUDO", 1 << 1),
        ("SUPPORT", 1 << 2),
        ("GROUP_OWNER", 1 << 3),
        ("GROUP_ADMIN", 1 << 4),
        ("GROUP_ADMIN_BAN", 1 << 5),
        ("GROUP_ADMIN_ADD_ADMINS", 1 << 6),
        ("GROUP_ADMIN_CHANGE_INFO", 1 << 7),
        ("GROUP_ADMIN_DELETE_MESSAGES", 1 << 8),
        ("GROUP_ADMIN_PIN_MESSAGES", 1 << 9),
        ("GROUP_ADMIN_INVITE_USERS", 1 << 10),
        ("PM", 1 << 11),
        ("GROUP", 1 << 12),
        ("EVERYONE", (1 << 13) - 1),
    ] {
        module.add(name, value)?;
    }
    Ok(())
}

fn fill_inline(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<InlineManager>()?;
    module.add_class::<InlineMessage>()?;
    module.add_class::<InlineCall>()?;
    Ok(())
}

fn fill_types(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add("Module", py.get_type::<Module>())?;
    module.add("Library", py.get_type::<Module>())?;
    module.add_class::<ModuleConfig>()?;
    module.add_class::<ConfigValue>()?;
    module.add_class::<ConfigCategory>()?;
    module.add_class::<InlineMessage>()?;
    module.add_class::<InlineCall>()?;
    module.add_class::<PointerDict>()?;
    module.add("LoadError", py.get_type::<LoadError>())?;
    module.add("SelfUnload", py.get_type::<SelfUnload>())?;
    module.add("SelfSuspend", py.get_type::<SelfSuspend>())?;
    Ok(())
}

pub fn register_modules(py: Python<'_>) -> PyResult<()> {
    // Serialize registration: parallel threads must not observe a
    // half-registered module tree. Waiting happens without the
    // GIL (py.detach) so the registering thread can proceed.
    use std::sync::{Condvar, OnceLock};
    // (registering, registered)
    static STATE: OnceLock<(Mutex<(bool, bool)>, Condvar)> = OnceLock::new();
    let (lock, condvar) = STATE.get_or_init(|| (Mutex::new((false, false)), Condvar::new()));
    loop {
        {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            if state.1 {
                return Ok(());
            }
            if !state.0 {
                state.0 = true;
                break;
            }
        }
        py.detach(|| {
            let state = lock.lock().unwrap_or_else(|e| e.into_inner());
            let _ = condvar
                .wait_timeout(state, std::time::Duration::from_millis(50))
                .unwrap_or_else(|e| e.into_inner());
        });
    }
    let result = register_modules_inner(py);
    {
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.0 = false;
        if result.is_ok() {
            state.1 = true;
        }
    }
    condvar.notify_all();
    result
}

fn register_modules_inner(py: Python<'_>) -> PyResult<()> {
    let sys = PyModule::import(py, "sys")?;
    let modules = sys.getattr("modules")?;
    if modules
        .get_item("rcub_rust_compat")
        .map(|v| !v.is_none())
        .unwrap_or(false)
    {
        return Ok(());
    }

    let loader = make_module(py, "loader")?;
    fill_loader(&loader)?;
    let utils = make_module(py, "utils")?;
    fill_utils(&utils)?;
    let security = make_module(py, "security")?;
    fill_security(&security)?;
    let inline = make_module(py, "inline")?;
    fill_inline(&inline)?;

    // Parent package for relative imports (`from .. import loader`).
    let parent = make_module(py, "rcub_modules")?;
    parent.setattr("__path__", PyList::empty(py))?;
    parent.add("loader", &loader)?;
    parent.add("utils", &utils)?;
    parent.add("security", &security)?;
    parent.add("inline", &inline)?;
    {
        let main_mod = make_module(py, "main")?;
        main_mod.add("__version__", "2.4.46")?;
        parent.add("main", main_mod)?;
        let types_mod = make_module(py, "types")?;
        fill_types(&types_mod)?;
        parent.add("types", types_mod)?;
        let validators_mod = make_module(py, "validators")?;
        fill_validators(&validators_mod)?;
        parent.add("validators", validators_mod)?;
        let database_mod = make_module(py, "database")?;
        database_mod.add_class::<Database>()?;
        parent.add("database", database_mod)?;
    }

    let mut register: Vec<(String, Bound<'_, PyModule>)> = vec![
        ("rcub_rust_compat".into(), parent.clone()),
        ("rcub_modules".into(), parent),
        ("rcub_modules.loader".into(), loader.clone()),
        ("rcub_modules.utils".into(), utils.clone()),
        ("rcub_modules.security".into(), security.clone()),
        ("rcub_modules.inline".into(), inline.clone()),
        ("loader".into(), loader.clone()),
        ("utils".into(), utils.clone()),
        ("security".into(), security.clone()),
    ];

    // Framework packages: same Rust surface under each import path.
    for framework in ["hikka", "heroku", "friendly_telegram", "ftg"] {
        let pkg = make_module(py, framework)?;
        pkg.setattr("__path__", PyList::empty(py))?;
        pkg.add("loader", &loader)?;
        pkg.add("utils", &utils)?;
        pkg.add("security", &security)?;
        pkg.add("inline", &inline)?;
        register.push((framework.into(), pkg.clone()));
        register.push((format!("{framework}.loader"), loader.clone()));
        register.push((format!("{framework}.utils"), utils.clone()));
        register.push((format!("{framework}.security"), security.clone()));
        register.push((format!("{framework}.inline"), inline.clone()));
        let types_mod = make_module(py, &format!("{framework}.types"))?;
        fill_types(&types_mod)?;
        pkg.add("types", &types_mod)?;
        register.push((format!("{framework}.types"), types_mod));
        let validators_mod = make_module(py, &format!("{framework}.validators"))?;
        fill_validators(&validators_mod)?;
        pkg.add("validators", &validators_mod)?;
        register.push((format!("{framework}.validators"), validators_mod));
        let database_mod = make_module(py, &format!("{framework}.database"))?;
        database_mod.add_class::<Database>()?;
        database_mod.add_class::<PointerDict>()?;
        pkg.add("database", &database_mod)?;
        register.push((format!("{framework}.database"), database_mod));
        let translations_mod = make_module(py, &format!("{framework}.translations"))?;
        translations_mod.add_class::<Translator>()?;
        translations_mod.add_class::<Strings>()?;
        pkg.add("translations", &translations_mod)?;
        register.push((format!("{framework}.translations"), translations_mod));
        let strings_mod = make_module(py, &format!("{framework}.strings"))?;
        strings_mod.add_class::<Strings>()?;
        strings_mod.add_class::<Translator>()?;
        register.push((format!("{framework}.strings"), strings_mod));
        let main_mod = make_module(py, &format!("{framework}.main"))?;
        main_mod.add("__version__", "2.4.46")?;
        main_mod.add("BASE_DIR", ".")?;
        pkg.add("main", &main_mod)?;
        register.push((format!("{framework}.main"), main_mod));
        let version_mod = make_module(py, &format!("{framework}.version"))?;
        version_mod.add("__version__", "2.4.46")?;
        version_mod.add("version", "2.4.46")?;
        pkg.add("version", &version_mod)?;
        register.push((format!("{framework}.version"), version_mod));
        let geek_mod = make_module(py, &format!("{framework}.geek"))?;
        geek_mod.add_function(wrap_pyfunction!(geek_compat, &geek_mod)?)?;
        geek_mod.add("compat", geek_mod.getattr("geek_compat")?)?;
        pkg.add("geek", &geek_mod)?;
        register.push((format!("{framework}.geek"), geek_mod));
        let inline_types = make_module(py, &format!("{framework}.inline.types"))?;
        fill_types(&inline_types)?;
        register.push((format!("{framework}.inline.types"), inline_types));
    }
    // rcub_modules mirrors (relative-import root)
    {
        let types_mod = make_module(py, "rcub_modules.types")?;
        fill_types(&types_mod)?;
        register.push(("rcub_modules.types".into(), types_mod));
        let validators_mod = make_module(py, "rcub_modules.validators")?;
        fill_validators(&validators_mod)?;
        register.push(("rcub_modules.validators".into(), validators_mod));
        let database_mod = make_module(py, "rcub_modules.database")?;
        database_mod.add_class::<Database>()?;
        database_mod.add_class::<PointerDict>()?;
        register.push(("rcub_modules.database".into(), database_mod));
        let inline_types = make_module(py, "rcub_modules.inline.types")?;
        fill_types(&inline_types)?;
        register.push(("rcub_modules.inline.types".into(), inline_types));
        let main_mod = make_module(py, "rcub_modules.main")?;
        main_mod.add("__version__", "2.4.46")?;
        main_mod.add("BASE_DIR", ".")?;
        register.push(("rcub_modules.main".into(), main_mod));
        let strings_mod = make_module(py, "rcub_modules.strings")?;
        strings_mod.add_class::<Strings>()?;
        register.push(("rcub_modules.strings".into(), strings_mod));
        let translations_mod = make_module(py, "rcub_modules.translations")?;
        translations_mod.add_class::<Translator>()?;
        register.push(("rcub_modules.translations".into(), translations_mod));
    }

    // Ataraxia: ataraxia.api surface.
    let ataraxia = make_module(py, "ataraxia")?;
    ataraxia.setattr("__path__", PyList::empty(py))?;
    let ataraxia_api = make_module(py, "ataraxia.api")?;
    fill_loader(&ataraxia_api)?;
    fill_utils(&ataraxia_api)?;
    ataraxia_api.add("Module", py.get_type::<Module>())?;
    ataraxia_api.add("Config", py.get_type::<ModuleConfig>())?;
    ataraxia_api.add("Option", py.get_type::<ConfigValue>())?;
    ataraxia_api.add_class::<Role>()?;
    ataraxia_api.add_class::<Guard>()?;
    ataraxia_api.add_class::<Filter>()?;
    ataraxia_api.add("filters", Py::new(py, Filters)?)?;
    ataraxia_api.add_function(wrap_pyfunction!(callback_decorator, &ataraxia_api)?)?;
    ataraxia_api.add("callback", ataraxia_api.getattr("callback_decorator")?)?;
    ataraxia_api.add_function(wrap_pyfunction!(inline_query_decorator, &ataraxia_api)?)?;
    ataraxia_api.add("inline_query", ataraxia_api.getattr("inline_query_decorator")?)?;
    ataraxia_api.add_function(wrap_pyfunction!(bot_event_decorator, &ataraxia_api)?)?;
    ataraxia_api.add("bot_event", ataraxia_api.getattr("bot_event_decorator")?)?;
    ataraxia_api.add_function(wrap_pyfunction!(raw_decorator, &ataraxia_api)?)?;
    ataraxia_api.add("raw", ataraxia_api.getattr("raw_decorator")?)?;
    let ataraxia_validators = make_module(py, "ataraxia.api.validators")?;
    fill_validators(&ataraxia_validators)?;
    ataraxia_api.add("validators", &ataraxia_validators)?;
    register.push(("ataraxia.api.validators".into(), ataraxia_validators));
    let ataraxia_utils = make_module(py, "ataraxia.api.utils")?;
    fill_utils(&ataraxia_utils)?;
    ataraxia_api.add("utils", &ataraxia_utils)?;
    register.push(("ataraxia.api.utils".into(), ataraxia_utils));
    ataraxia.add("api", &ataraxia_api)?;
    ataraxia.add("loader", &loader)?;
    ataraxia.add("utils", &utils)?;
    ataraxia.add("security", &security)?;
    ataraxia.add("inline", &inline)?;
    register.push(("ataraxia.loader".into(), loader.clone()));
    register.push(("ataraxia.utils".into(), utils.clone()));
    register.push(("ataraxia.security".into(), security.clone()));
    register.push(("ataraxia.inline".into(), inline.clone()));
    register.push(("ataraxia".into(), ataraxia));
    register.push(("ataraxia.api".into(), ataraxia_api));

    // MCUB: core.lib.loader.* + module_config + types.
    let core = make_module(py, "core")?;
    core.setattr("__path__", PyList::empty(py))?;
    let core_lib = make_module(py, "core.lib")?;
    core_lib.setattr("__path__", PyList::empty(py))?;
    let core_loader = make_module(py, "core.lib.loader")?;
    core_loader.setattr("__path__", PyList::empty(py))?;
    fill_loader(&core_loader)?;
    let module_base = make_module(py, "core.lib.loader.module_base")?;
    module_base.add_class::<Module>()?;
    module_base.add("ModuleBase", py.get_type::<Module>())?;
    module_base.add_function(wrap_pyfunction!(command, &module_base)?)?;
    module_base.add_function(wrap_pyfunction!(watcher, &module_base)?)?;
    module_base.add_function(wrap_pyfunction!(loop_decorator, &module_base)?)?;
    module_base.add("loop", module_base.getattr("loop_decorator")?)?;
    module_base.add_function(wrap_pyfunction!(bot_command, &module_base)?)?;
    module_base.add_function(wrap_pyfunction!(guest_command, &module_base)?)?;
    module_base.add_function(wrap_pyfunction!(callback_decorator, &module_base)?)?;
    module_base.add("callback", module_base.getattr("callback_decorator")?)?;
    module_base.add_function(wrap_pyfunction!(event_decorator, &module_base)?)?;
    module_base.add("event", module_base.getattr("event_decorator")?)?;
    module_base.add_function(wrap_pyfunction!(method_decorator, &module_base)?)?;
    module_base.add("method", module_base.getattr("method_decorator")?)?;
    module_base.add_function(wrap_pyfunction!(owner_only_decorator, &module_base)?)?;
    module_base.add("owner_only", module_base.getattr("owner_only_decorator")?)?;
    module_base.add_function(wrap_pyfunction!(permissions_decorator, &module_base)?)?;
    module_base.add("permissions", module_base.getattr("permissions_decorator")?)?;
    module_base.add_function(wrap_pyfunction!(error_handler_decorator, &module_base)?)?;
    module_base.add("error_handler", module_base.getattr("error_handler_decorator")?)?;
    let module_config = make_module(py, "core.lib.loader.module_config")?;
    module_config.add_class::<ModuleConfig>()?;
    module_config.add_class::<ConfigValue>()?;
    fill_validators(&module_config)?;
    for ui_name in ["List", "DictType", "Buttons", "Row", "Divider", "Url",
                    "Callback", "Status", "Notice", "Answer", "Group"] {
        module_config.add(ui_name, py.get_type::<ConfigValue>())?;
    }
    // core_inline.api.inline + mcub_utils surfaces (terminal.py imports)
    let core_inline = make_module(py, "core_inline")?;
    core_inline.setattr("__path__", PyList::empty(py))?;
    let core_inline_api = make_module(py, "core_inline.api")?;
    core_inline_api.setattr("__path__", PyList::empty(py))?;
    let core_inline_inline = make_module(py, "core_inline.api.inline")?;
    core_inline_inline.add_function(wrap_pyfunction!(make_cb_button, &core_inline_inline)?)?;
    core_inline_api.add("inline", &core_inline_inline)?;
    core_inline.add("api", &core_inline_api)?;
    register.push(("core_inline".into(), core_inline));
    register.push(("core_inline.api".into(), core_inline_api));
    register.push(("core_inline.api.inline".into(), core_inline_inline));
    let inline_message_mod = make_module(py, "core.lib.types.inline_message")?;
    inline_message_mod.add_class::<InlineMessage>()?;
    inline_message_mod.add_function(wrap_pyfunction!(normalize_inline_message_id, &inline_message_mod)?)?;
    inline_message_mod.add("_normalize_inline_message_id", inline_message_mod.getattr("normalize_inline_message_id")?)?;
    register.push(("core.lib.types.inline_message".into(), inline_message_mod));
    let mcub_utils = make_module(py, "mcub_utils")?;
    mcub_utils.setattr("__path__", PyList::empty(py))?;
    let mcub_utils_utils = make_module(py, "mcub_utils.utils")?;
    mcub_utils_utils.setattr("__path__", PyList::empty(py))?;
    fill_utils(&mcub_utils_utils)?;
    let mcub_strings = make_module(py, "mcub_utils.utils.strings")?;
    mcub_strings.add_class::<Strings>()?;
    let mcub_tg_emoji = make_module(py, "mcub_utils.utils.tg_emoji")?;
    mcub_tg_emoji.add_function(wrap_pyfunction!(account_has_premium, &mcub_tg_emoji)?)?;
    mcub_tg_emoji.add_function(wrap_pyfunction!(tg_emoji_to_link, &mcub_tg_emoji)?)?;
    mcub_utils_utils.add("strings", &mcub_strings)?;
    mcub_utils_utils.add("tg_emoji", &mcub_tg_emoji)?;
    mcub_utils.add("utils", &mcub_utils_utils)?;
    register.push(("mcub_utils".into(), mcub_utils));
    register.push(("mcub_utils.utils".into(), mcub_utils_utils));
    register.push(("mcub_utils.utils.strings".into(), mcub_strings));
    register.push(("mcub_utils.utils.tg_emoji".into(), mcub_tg_emoji));
    // Telethon minimum surface (modules import it at top level)
    for top in ["telethon", "herokutl", "hikkatl", "ataraxiatl"] {
        let pkg = make_module(py, top)?;
        pkg.setattr("__path__", PyList::empty(py))?;
        pkg.add_class::<Button>()?;
        pkg.add("TelegramClient", py.get_type::<SecurityManager>())?;
        let functions_mod = make_module(py, &format!("{top}.functions"))?;
        functions_mod.setattr("__path__", PyList::empty(py))?;
        pkg.add("functions", &functions_mod)?;
        let types_mod = make_module(py, &format!("{top}.types"))?;
        types_mod.add_class::<TelethonMessage>()?;
        types_mod.add("Message", py.get_type::<TelethonMessage>())?;
        types_mod.add("User", py.get_type::<TelethonMessage>())?;
        types_mod.add("Chat", py.get_type::<TelethonMessage>())?;
        types_mod.add("Channel", py.get_type::<TelethonMessage>())?;
        pkg.add("types", &types_mod)?;
        register.push((format!("{top}.functions"), functions_mod));
        register.push((format!("{top}.types"), types_mod));
        let tl = make_module(py, &format!("{top}.tl"))?;
        tl.setattr("__path__", PyList::empty(py))?;
        let tl_types = make_module(py, &format!("{top}.tl.types"))?;
        tl_types.add_class::<TelethonMessage>()?;
        tl_types.add("Message", py.get_type::<TelethonMessage>())?;
        tl_types.add("User", py.get_type::<TelethonMessage>())?;
        tl_types.add("Chat", py.get_type::<TelethonMessage>())?;
        tl_types.add("Channel", py.get_type::<TelethonMessage>())?;
        tl_types.add("MessageEntityMentionName", py.get_type::<TelethonMessage>())?;
        let tl_functions = make_module(py, &format!("{top}.tl.functions"))?;
        tl_functions.setattr("__path__", PyList::empty(py))?;
        let tl_functions_messages = make_module(py, &format!("{top}.tl.functions.messages"))?;
        tl_functions_messages.add("MarkDialogUnreadRequest", py.get_type::<Filter>())?;
        tl_functions_messages.add("GetPeerSettingsRequest", py.get_type::<Filter>())?;
        tl_functions.add("messages", &tl_functions_messages)?;
        tl.add("functions", &tl_functions)?;
        register.push((format!("{top}.tl.functions"), tl_functions));
        register.push((format!("{top}.tl.functions.messages"), tl_functions_messages));
        tl.add("types", &tl_types)?;
        pkg.add("tl", &tl)?;
        let errors = make_module(py, &format!("{top}.errors"))?;
        errors.add("FloodWaitError", py.get_type::<FloodWaitError>())?;
        errors.add("RPCError", py.get_type::<RPCError>())?;
        pkg.add("errors", &errors)?;
        let events = make_module(py, &format!("{top}.events"))?;
        events.add("NewMessage", py.get_type::<Filter>())?;
        events.add("MessageEdited", py.get_type::<Filter>())?;
        events.add("CallbackQuery", py.get_type::<Filter>())?;
        events.add("InlineQuery", py.get_type::<Filter>())?;
        pkg.add("events", &events)?;
        let tl_utils = make_module(py, &format!("{top}.utils"))?;
        fill_utils(&tl_utils)?;
        pkg.add("utils", &tl_utils)?;
        register.push((top.into(), pkg));
        register.push((format!("{top}.tl"), tl));
        register.push((format!("{top}.tl.types"), tl_types));
        register.push((format!("{top}.errors"), errors));
        register.push((format!("{top}.events"), events));
        register.push((format!("{top}.utils"), tl_utils));
    }
    let core_types = make_module(py, "core.lib.types")?;
    core_types.add("Event", py.get_type::<Module>())?;
    core_lib.add("loader", &core_loader)?;
    core_lib.add("types", &core_types)?;
    core.add("lib", &core_lib)?;
    register.push(("core".into(), core));
    register.push(("core.lib".into(), core_lib));
    register.push(("core.lib.loader".into(), core_loader));
    register.push(("core.lib.loader.module_base".into(), module_base));
    register.push(("core.lib.loader.module_config".into(), module_config));
    register.push(("core.lib.types".into(), core_types));

    for (name, module) in register {
        modules.set_item(name, module)?;
    }
    register_deep(py)
}

// ---------------------------------------------------------------------------
// Extended surface: errors, inline units, pointers, strings, filters
// ---------------------------------------------------------------------------

pyo3::create_exception!(rcub_rust_compat, CoreOverwriteError, pyo3::exceptions::PyException);
pyo3::create_exception!(rcub_rust_compat, CoreUnloadError, pyo3::exceptions::PyException);
pyo3::create_exception!(rcub_rust_compat, SelfUnload, pyo3::exceptions::PyException);
pyo3::create_exception!(rcub_rust_compat, SelfSuspend, pyo3::exceptions::PyException);
pyo3::create_exception!(rcub_rust_compat, StopLoop, pyo3::exceptions::PyException);
pyo3::create_exception!(rcub_rust_compat, ValidationError, pyo3::exceptions::PyValueError);

/// inline.types.InlineMessage / InlineCall / BotMessage /
/// BotInlineCall / InlineQuery (subclasses registered in
/// register_deep). Dual-mode constructors: Hikka positional forms
/// (InlineCall(data, unit_id, inline, chat_id=, message_id=,
/// from_user_id=), BotMessage(chat_id, message_id, inline,
/// unit_id), InlineQuery(query_id=, query=, offset=, user_id=))
/// and plain InlineMessage(text).
#[pyclass(module = "rcub_rust_compat", subclass)]
#[derive(Default)]
pub struct InlineMessage {
    pub text: String,
    pub data: Option<Py<PyAny>>,
    pub unit_id: Option<String>,
    pub chat_id: Option<i64>,
    pub message_id: Option<i64>,
    pub from_user_id: Option<i64>,
    pub query_id: Option<Py<PyAny>>,
    pub query: String,
    pub offset: String,
    pub form: Option<Py<PyAny>>,
    pub inline_manager: Option<Py<PyAny>>,
    pub edits: Arc<Mutex<Vec<String>>>,
    pub answers: Arc<Mutex<Vec<String>>>,
}

impl InlineMessage {
    fn class_name(slf: &Bound<'_, Self>) -> String {
        slf.get_type()
            .getattr("__name__")
            .and_then(|n| n.extract::<String>())
            .unwrap_or_default()
    }
}

#[pymethods]
impl InlineMessage {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self::default()
    }

    #[pyo3(signature = (*args, **kwargs))]
    fn __init__(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let py = slf.py();
        let class = Self::class_name(&slf);
        let kw = |name: &str| -> Option<Py<PyAny>> {
            kwargs
                .and_then(|k| k.get_item(name).ok().flatten())
                .map(|v| v.unbind())
        };
        let kw_str = |name: &str| -> Option<String> {
            kw(name).and_then(|v| v.bind(py).extract::<String>().ok())
        };
        let kw_i64 = |name: &str| -> Option<i64> {
            kw(name).and_then(|v| v.bind(py).extract::<i64>().ok())
        };
        let mut borrowed = slf.borrow_mut();
        borrowed.text = kw_str("text").unwrap_or_default();
        borrowed.data = kw("data");
        borrowed.unit_id = kw_str("unit_id").or_else(|| kw_str("form_id"));
        borrowed.chat_id = kw_i64("chat_id");
        borrowed.message_id = kw_i64("message_id").or_else(|| kw_i64("id"));
        borrowed.from_user_id =
            kw_i64("from_user_id").or_else(|| kw_i64("user_id"));
        borrowed.query_id = kw("query_id");
        borrowed.query = kw_str("query").unwrap_or_default();
        borrowed.offset = kw("offset")
            .and_then(|v| {
                v.bind(py)
                    .extract::<String>()
                    .ok()
                    .or_else(|| v.bind(py).str().ok().map(|s| s.to_string()))
            })
            .unwrap_or_default();
        borrowed.form = kw("form");
        borrowed.inline_manager = kw("inline_manager")
            .or_else(|| kw("inline_proxy"))
            .or_else(|| kw("inline"));
        // Positional forms by class.
        let arg = |i: usize| args.get_item(i).ok();
        match class.as_str() {
            "InlineCall" | "BotInlineCall" => {
                if let Some(data) = arg(0) {
                    borrowed.data = Some(data.unbind());
                }
                if let Some(unit) = arg(1) {
                    borrowed.unit_id = unit.extract::<String>().ok();
                }
                if let Some(inline) = arg(2) {
                    borrowed.inline_manager = Some(inline.unbind());
                }
            }
            "BotMessage" | "BotInlineMessage" => {
                if let Some(chat) = arg(0) {
                    borrowed.chat_id = chat.extract::<i64>().ok();
                }
                if let Some(message) = arg(1) {
                    borrowed.message_id = message.extract::<i64>().ok();
                }
                if let Some(inline) = arg(2) {
                    borrowed.inline_manager = Some(inline.unbind());
                }
                if let Some(unit) = arg(3) {
                    borrowed.unit_id = unit.extract::<String>().ok();
                }
            }
            "InlineQuery" => {
                if let Some(query_id) = arg(0) {
                    if borrowed.query_id.is_none() {
                        borrowed.query_id = Some(query_id.unbind());
                    }
                }
                if let Some(query) = arg(1) {
                    if borrowed.query.is_empty() {
                        borrowed.query =
                            query.extract::<String>().unwrap_or_default();
                    }
                }
            }
            _ => {
                if let Some(first) = arg(0) {
                    if let Ok(text) = first.extract::<String>() {
                        if borrowed.text.is_empty() {
                            borrowed.text = text;
                        }
                    }
                }
                if let Some(unit) = arg(1) {
                    if borrowed.unit_id.is_none() {
                        borrowed.unit_id = unit.extract::<String>().ok();
                    }
                }
            }
        }
        if borrowed.text.is_empty() && !borrowed.query.is_empty() {
            borrowed.text = borrowed.query.clone();
        }
        Ok(())
    }

    #[getter]
    fn text(&self) -> String {
        self.text.clone()
    }
    #[setter]
    fn set_text(&mut self, value: String) {
        self.text = value;
    }
    #[getter]
    fn data(&self, py: Python<'_>) -> Py<PyAny> {
        self.data
            .as_ref()
            .map(|d| d.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[getter]
    fn unit_id(&self, py: Python<'_>) -> Py<PyAny> {
        match &self.unit_id {
            Some(id) => id
                .clone()
                .into_pyobject(py)
                .map(|s| s.to_owned().into_any().unbind())
                .unwrap_or_else(|_| py.None()),
            None => py.None(),
        }
    }
    #[getter]
    fn form_id(&self, py: Python<'_>) -> Py<PyAny> {
        self.unit_id(py)
    }
    #[getter]
    fn chat_id(&self, py: Python<'_>) -> Py<PyAny> {
        match self.chat_id {
            Some(id) => id
                .into_pyobject(py)
                .map(|v| v.to_owned().into_any().unbind())
                .unwrap_or_else(|_| py.None()),
            None => py.None(),
        }
    }
    #[getter]
    fn message_id(&self, py: Python<'_>) -> Py<PyAny> {
        match self.message_id {
            Some(id) => id
                .into_pyobject(py)
                .map(|v| v.to_owned().into_any().unbind())
                .unwrap_or_else(|_| py.None()),
            None => py.None(),
        }
    }
    #[getter]
    fn id(&self, py: Python<'_>) -> Py<PyAny> {
        self.message_id(py)
    }
    #[getter]
    fn from_user_id(&self, py: Python<'_>) -> Py<PyAny> {
        match self.from_user_id {
            Some(id) => id
                .into_pyobject(py)
                .map(|v| v.to_owned().into_any().unbind())
                .unwrap_or_else(|_| py.None()),
            None => py.None(),
        }
    }
    #[getter]
    fn from_user(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let types = PyModule::import(py, "types")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("id", self.from_user_id(py))?;
        Ok(types
            .getattr("SimpleNamespace")?
            .call((), Some(&kwargs))?
            .unbind())
    }
    #[getter]
    fn query_id(&self, py: Python<'_>) -> Py<PyAny> {
        self.query_id
            .as_ref()
            .map(|q| q.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[getter]
    fn query(&self) -> String {
        self.query.clone()
    }
    #[getter]
    fn offset(&self) -> String {
        self.offset.clone()
    }
    #[getter]
    fn args(&self) -> String {
        // InlineQuery.args: query after the first word.
        match self.query.split_once(char::is_whitespace) {
            Some((_, rest)) => rest.trim_start().to_string(),
            None => String::new(),
        }
    }
    #[getter]
    fn form(&self, py: Python<'_>) -> Py<PyAny> {
        self.form
            .as_ref()
            .map(|f| f.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[getter]
    fn message(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }
    #[getter]
    fn inline_manager(&self, py: Python<'_>) -> Py<PyAny> {
        self.inline_manager
            .as_ref()
            .map(|m| m.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[getter]
    fn default_parse_mode(&self) -> &'static str {
        "html"
    }
    #[getter]
    fn outgoing(&self) -> bool {
        true
    }

    #[classmethod]
    #[pyo3(signature = (event, kernel=None))]
    fn from_event(
        cls: &Bound<'_, PyType>,
        event: Bound<'_, PyAny>,
        kernel: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = kernel;
        let text = message_text(&event);
        let kwargs = PyDict::new(cls.py());
        kwargs.set_item("text", text)?;
        if let Ok(chat_id) = event.getattr("chat_id") {
            kwargs.set_item("chat_id", chat_id)?;
        }
        if let Ok(id) = event.getattr("id") {
            kwargs.set_item("message_id", id)?;
        }
        Ok(cls.call((), Some(&kwargs))?.unbind())
    }

    #[pyo3(signature = (text=None, *args, **kwargs))]
    fn edit(
        &self,
        py: Python<'_>,
        text: Option<String>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        self.edits.lock().unwrap().push(text.unwrap_or_default());
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn edit_rich(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let text = kwargs
            .and_then(|k| {
                k.get_item("html")
                    .ok()
                    .flatten()
                    .or_else(|| k.get_item("text").ok().flatten())
            })
            .and_then(|v| v.extract::<String>().ok())
            .or_else(|| {
                args.get_item(0)
                    .ok()
                    .and_then(|v| v.extract::<String>().ok())
            })
            .unwrap_or_default();
        self.edits.lock().unwrap().push(text);
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (text=None, *args, **kwargs))]
    fn reply(
        &self,
        py: Python<'_>,
        text: Option<String>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        self.edits.lock().unwrap().push(text.unwrap_or_default());
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (text=None, *args, **kwargs))]
    fn answer(
        &self,
        py: Python<'_>,
        text: Option<Py<PyAny>>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        let text = text.unwrap_or_else(|| py.None());
        let rendered = text
            .bind(py)
            .extract::<String>()
            .unwrap_or_else(|_| {
                text.bind(py)
                    .repr()
                    .map(|r| r.to_string())
                    .unwrap_or_default()
            });
        self.answers.lock().unwrap().push(rendered);
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (photo=None, caption=None, **_kwargs))]
    fn answer_photo(
        &self,
        py: Python<'_>,
        photo: Option<Py<PyAny>>,
        caption: Option<String>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = photo;
        self.answers
            .lock()
            .unwrap()
            .push(caption.unwrap_or_default());
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn delete(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn unload(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn click(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    // InlineQuery article helpers.
    #[pyo3(signature = (title=None, html=None, markdown=None, **_kwargs))]
    fn rich_article(
        &self,
        py: Python<'_>,
        title: Option<String>,
        html: Option<String>,
        markdown: Option<String>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let article = PyDict::new(py);
        article.set_item("title", title.unwrap_or_default())?;
        article.set_item("text", html.or(markdown).unwrap_or_default())?;
        self.answers
            .lock()
            .unwrap()
            .push(article.repr()?.to_string());
        Ok(AwaitableValue::new(
            py,
            article.into_any(),
        )?
        .into_any())
    }
    fn e400(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.rich_article(py, Some("400".into()), None, None, None)
    }
    fn e403(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.rich_article(py, Some("403".into()), None, None, None)
    }
    fn e404(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.rich_article(py, Some("404".into()), None, None, None)
    }
    fn e426(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.rich_article(py, Some("426".into()), None, None, None)
    }
    fn e500(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.rich_article(py, Some("500".into()), None, None, None)
    }
    fn __bool__(&self) -> bool {
        true
    }
}

/// InlineCall is InlineMessage with callback data (registered as a
/// subclass in register_deep; this alias keeps Rust references).
pub type InlineCall = InlineMessage;

/// inline.types.InlineResults: list of article dicts with builder
/// helpers (add_article/article/photo/document/game).
#[pyclass(module = "rcub_rust_compat", subclass, extends = PyList, name = "InlineResults")]
pub struct InlineResults;

#[pymethods]
impl InlineResults {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(_args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> Self {
        Self
    }
    #[pyo3(signature = (title=None, text=None, description=None, buttons=None, **kwargs))]
    fn add_article(
        slf: Bound<'_, Self>,
        title: Option<String>,
        text: Option<String>,
        description: Option<String>,
        buttons: Option<Py<PyAny>>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let article = PyDict::new(py);
        article.set_item("title", title.unwrap_or_default())?;
        article.set_item("text", text.unwrap_or_default())?;
        article.set_item("description", description.unwrap_or_default())?;
        if let Some(buttons) = buttons {
            article.set_item("buttons", buttons)?;
        }
        if let Some(kwargs) = kwargs {
            for (k, v) in kwargs.iter() {
                article.set_item(k, v)?;
            }
        }
        slf.as_super().append(article.clone())?;
        Ok(article.into_any().unbind())
    }
    #[pyo3(signature = (title=None, text=None, description=None, buttons=None, **kwargs))]
    fn article(
        slf: Bound<'_, Self>,
        title: Option<String>,
        text: Option<String>,
        description: Option<String>,
        buttons: Option<Py<PyAny>>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Self::add_article(slf, title, text, description, buttons, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn photo(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Self::media(slf, "photo", args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn document(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Self::media(slf, "document", args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn game(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Self::media(slf, "game", args, kwargs)
    }
}

impl InlineResults {
    fn media(
        slf: Bound<'_, Self>,
        kind: &str,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let item = PyDict::new(py);
        item.set_item("type", kind)?;
        if let Ok(first) = args.get_item(0) {
            item.set_item("media", first)?;
        }
        if let Some(kwargs) = kwargs {
            for (k, v) in kwargs.iter() {
                item.set_item(k, v)?;
            }
        }
        slf.as_super().append(item.clone())?;
        Ok(item.into_any().unbind())
    }
}

/// inline.core.InlineUnit base: units delegate to the manager.
#[pyclass(module = "rcub_rust_compat", subclass)]
pub struct InlineUnit {
    manager: Option<Py<InlineManager>>,
}

impl InlineUnit {
    fn manager(&self, py: Python<'_>) -> PyResult<Py<InlineManager>> {
        match &self.manager {
            Some(manager) => Ok(manager.clone_ref(py)),
            None => Py::new(py, InlineManager::default()),
        }
    }
}

#[pymethods]
impl InlineUnit {
    #[new]
    #[pyo3(signature = (manager=None, *_args, **_kwargs))]
    fn new(
        manager: Option<Py<InlineManager>>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self { manager }
    }
    #[getter]
    fn inline_manager(&self, py: Python<'_>) -> PyResult<Py<InlineManager>> {
        self.manager(py)
    }
}

macro_rules! inline_unit {
    ($name:ident, $pyname:literal, $method:ident) => {
        #[pyclass(module = "rcub_rust_compat", subclass, extends = InlineUnit, name = $pyname)]
        pub struct $name;
        #[pymethods]
        impl $name {
            #[new]
            #[pyo3(signature = (manager=None, *_args, **_kwargs))]
            fn new(
                manager: Option<Py<InlineManager>>,
                _args: &Bound<'_, PyTuple>,
                _kwargs: Option<&Bound<'_, PyDict>>,
            ) -> (Self, InlineUnit) {
                (Self, InlineUnit { manager })
            }
            #[pyo3(signature = (*args, **kwargs))]
            fn $method(
                slf: Bound<'_, Self>,
                args: &Bound<'_, PyTuple>,
                kwargs: Option<&Bound<'_, PyDict>>,
            ) -> PyResult<Py<PyAny>> {
                let py = slf.py();
                let manager = slf.as_super().borrow().manager(py)?;
                manager
                    .bind(py)
                    .call_method(stringify!($method), args, kwargs)
                    .map(|v| v.unbind())
            }
        }
    };
}
inline_unit!(InlineFormUnit, "Form", form);
inline_unit!(InlineGalleryUnit, "Gallery", gallery);
inline_unit!(InlineListUnit, "List", list);
inline_unit!(InlineQueryGalleryUnit, "QueryGallery", query_gallery);
inline_unit!(InlineGuestUnit, "Guest", answer_guest);
inline_unit!(InlineScreensUnit, "Screens", show);

#[pyclass(module = "rcub_rust_compat", subclass, extends = InlineUnit, name = "Events")]
pub struct InlineEventsUnit;

#[pymethods]
impl InlineEventsUnit {
    #[new]
    #[pyo3(signature = (manager=None, *_args, **_kwargs))]
    fn new(
        manager: Option<Py<InlineManager>>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> (Self, InlineUnit) {
        (Self, InlineUnit { manager })
    }
    #[pyo3(signature = (handler, *args, **kwargs))]
    fn register_bot_update_handler(
        slf: Bound<'_, Self>,
        handler: Py<PyAny>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let manager = slf.as_super().borrow().manager(py)?;
        Ok(manager
            .bind(py)
            .call_method("register_bot_update_handler", {
                let mut all = vec![handler];
                all.extend(args.iter().map(|a| a.unbind()));
                PyTuple::new(py, all)?
            }, kwargs)?
            .unbind())
    }
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = InlineUnit, name = "BotPM")]
pub struct InlineBotPmUnit;

#[pymethods]
impl InlineBotPmUnit {
    #[new]
    #[pyo3(signature = (manager=None, *_args, **_kwargs))]
    fn new(
        manager: Option<Py<InlineManager>>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> (Self, InlineUnit) {
        (Self, InlineUnit { manager })
    }
    #[pyo3(signature = (key, value=None, **kwargs))]
    fn set_fsm_state(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        value: Option<Py<PyAny>>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let manager = slf.as_super().borrow().manager(py)?;
        Ok(manager
            .bind(py)
            .call_method("set_fsm_state", (key, value), kwargs)?
            .unbind())
    }
    #[pyo3(signature = (key, default=None))]
    fn get_fsm_state(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let manager = slf.as_super().borrow().manager(py)?;
        Ok(manager
            .bind(py)
            .call_method1("get_fsm_state", (key, default))?
            .unbind())
    }
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = InlineUnit, name = "TokenObtainment")]
pub struct InlineTokenUnit;

#[pymethods]
impl InlineTokenUnit {
    #[new]
    #[pyo3(signature = (manager=None, *_args, **_kwargs))]
    fn new(
        manager: Option<Py<InlineManager>>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> (Self, InlineUnit) {
        (Self, InlineUnit { manager })
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn obtain_token(
        &self,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Err(PyNotImplementedError::new_err(
            "inline token obtainment is owned by the RCUB kernel, \
             not available to modules",
        ))
    }
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = InlineUnit, name = "Utils")]
pub struct InlineUtilsUnit;

#[pymethods]
impl InlineUtilsUnit {
    #[new]
    #[pyo3(signature = (manager=None, *_args, **_kwargs))]
    fn new(
        manager: Option<Py<InlineManager>>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> (Self, InlineUnit) {
        (Self, InlineUnit { manager })
    }
    #[staticmethod]
    #[pyo3(signature = (markup=None, **_kwargs))]
    fn generate_markup(
        py: Python<'_>,
        markup: Option<Py<PyAny>>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let manager = InlineManager::default();
        manager.generate_markup(py, markup, None, None)
    }
    #[staticmethod]
    fn sanitise_text(text: String) -> String {
        sanitise_text_impl(&text)
    }
    #[staticmethod]
    fn sanitize_text(text: String) -> String {
        sanitise_text_impl(&text)
    }
    #[staticmethod]
    #[pyo3(signature = (callback, total_pages, unit_id=None, current_page=None, **kwargs))]
    fn build_pagination(
        py: Python<'_>,
        callback: Py<PyAny>,
        total_pages: i64,
        unit_id: Option<String>,
        current_page: Option<i64>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        InlineManager::default().build_pagination(
            py,
            callback,
            total_pages,
            unit_id,
            current_page,
            kwargs,
        )
    }
    #[pyo3(signature = (func, user=None, **kwargs))]
    fn check_inline_security(
        slf: Bound<'_, Self>,
        func: Py<PyAny>,
        user: Option<Py<PyAny>>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let manager = slf.as_super().borrow().manager(py)?;
        Ok(manager
            .bind(py)
            .call_method("check_inline_security", (func, user), kwargs)?
            .unbind())
    }
}

// ---------------------------------------------------------------------------
// Pointers + pointers-middleware (hikka/heroku/ataraxia pointers.py,
// hikka database.py nested/typed pointers, FTG pointer facades).
//
// PointerDict/PointerList are real dict/list subclasses. Every
// mutation saves a plain (unwrapped, deep-copied) snapshot through
// the setter; nested dict/list values are wrapped in
// NestedPointerDict/List whose mutations save through the top
// pointer; item_type=NamedTuple converts on read/write and stores
// _asdict() shapes. Constructor forms: (setter, initial),
// (db, module, key, default) upstream, (initial,) / () standalone.
// ---------------------------------------------------------------------------

#[pyclass(module = "rcub_rust_compat")]
pub struct DbSaveCallback {
    store: Option<DbStore>,
    db: Option<Py<PyAny>>,
    owner: String,
    key: String,
}

#[pymethods]
impl DbSaveCallback {
    #[pyo3(signature = (value=None))]
    fn __call__(&self, py: Python<'_>, value: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
        let value = value.unwrap_or_else(|| py.None());
        if let Some(store) = &self.store {
            store
                .lock()
                .unwrap()
                .insert((self.owner.clone(), self.key.clone()), value);
            return Ok(py.None());
        }
        if let Some(db) = &self.db {
            return Ok(db
                .bind(py)
                .call_method1("set", (self.owner.clone(), self.key.clone(), value))?
                .unbind());
        }
        Ok(py.None())
    }
}

/// Callable that re-saves a parent pointer (nested containers).
#[pyclass(module = "rcub_rust_compat")]
pub struct ParentSaveCallback {
    parent: Py<PyAny>,
}

#[pymethods]
impl ParentSaveCallback {
    #[pyo3(signature = (*_args, **_kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(self
            .parent
            .bind(py)
            .call_method0("_save")?
            .unbind())
    }
}

fn unwrap_nested(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if let Ok(dict) = value.cast::<PyDict>() {
        let out = PyDict::new(py);
        for (k, v) in dict.iter() {
            out.set_item(k, unwrap_nested(py, &v)?)?;
        }
        return Ok(out.into_any().unbind());
    }
    if let Ok(list) = value.cast::<PyList>() {
        let out = PyList::empty(py);
        for item in list.iter() {
            out.append(unwrap_nested(py, &item)?)?;
        }
        return Ok(out.into_any().unbind());
    }
    if let Ok(asdict) = value.getattr("_asdict") {
        if asdict.is_callable() {
            let plain = asdict.call0()?;
            return unwrap_nested(py, &plain);
        }
    }
    if let Ok(tuple) = value.cast::<PyTuple>() {
        let out = PyList::empty(py);
        for item in tuple.iter() {
            out.append(unwrap_nested(py, &item)?)?;
        }
        return Ok(out.into_any().unbind());
    }
    Ok(value.clone().unbind())
}

fn convert_item(
    py: Python<'_>,
    item_type: &Option<Py<PyAny>>,
    value: Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let Some(item_type) = item_type else {
        return Ok(value.unbind());
    };
    let item_type = item_type.bind(py);
    if value.is_instance(item_type)? {
        return Ok(value.unbind());
    }
    if let Ok(dict) = value.cast::<PyDict>() {
        if let Ok(converted) = item_type.call((), Some(dict)) {
            return Ok(converted.unbind());
        }
    }
    if let Ok(list) = value.cast::<PyList>() {
        let args = PyTuple::new(py, list.iter())?;
        if let Ok(converted) = item_type.call1(args) {
            return Ok(converted.unbind());
        }
    }
    if let Ok(tuple) = value.cast::<PyTuple>() {
        if let Ok(converted) = item_type.call1(tuple.clone()) {
            return Ok(converted.unbind());
        }
    }
    Ok(value.unbind())
}

fn wrap_nested(
    py: Python<'_>,
    value: Bound<'_, PyAny>,
    parent_save: &Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    if value.cast::<NestedPointerDict>().is_ok()
        || value.cast::<NestedPointerList>().is_ok()
    {
        return Ok(value.unbind());
    }
    if let Ok(dict) = value.cast::<PyDict>() {
        let nested = Py::new(
            py,
            NestedPointerDict { parent_save: parent_save.clone_ref(py) },
        )?;
        let bound = nested.bind(py);
        for (k, v) in dict.iter() {
            let wrapped = wrap_nested(py, v, parent_save)?;
            bound.as_super().set_item(k, wrapped)?;
        }
        return Ok(nested.into_any());
    }
    if let Ok(list) = value.cast::<PyList>() {
        let nested = Py::new(
            py,
            NestedPointerList { parent_save: parent_save.clone_ref(py) },
        )?;
        let bound = nested.bind(py);
        for item in list.iter() {
            let wrapped = wrap_nested(py, item, parent_save)?;
            bound.as_super().append(wrapped)?;
        }
        return Ok(nested.into_any());
    }
    Ok(value.unbind())
}

fn parent_save_for(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    Ok(Py::new(py, ParentSaveCallback { parent: obj.clone().unbind() })?.into_any())
}

fn call_save(py: Python<'_>, save: &Option<Py<PyAny>>, snapshot: Py<PyAny>) {
    if let Some(save) = save {
        let save = save.bind(py);
        if save.call1((snapshot.clone_ref(py),)).is_err() {
            let _ = save.call0();
        }
    }
}

/// Parse pointer constructor forms into (save, initial, item_type).
fn parse_pointer_args(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
    want_dict: bool,
) -> PyResult<(Option<Py<PyAny>>, Py<PyAny>, Option<Py<PyAny>>)> {
    let mut item_type = kwargs
        .and_then(|k| k.get_item("item_type").ok().flatten())
        .map(|v| v.unbind());
    let empty = || -> Py<PyAny> {
        if want_dict {
            PyDict::new(py).into_any().unbind()
        } else {
            PyList::empty(py).into_any().unbind()
        }
    };
    if args.is_empty() {
        let initial = kwargs
            .and_then(|k| {
                k.get_item("initial")
                    .ok()
                    .flatten()
                    .or_else(|| k.get_item("data").ok().flatten())
                    .or_else(|| k.get_item("default").ok().flatten())
            })
            .map(|v| v.unbind())
            .unwrap_or_else(empty);
        let save = kwargs
            .and_then(|k| {
                k.get_item("setter")
                    .ok()
                    .flatten()
                    .or_else(|| k.get_item("save").ok().flatten())
            })
            .map(|v| v.unbind());
        return Ok((save, initial, item_type));
    }
    let first = args.get_item(0)?;
    // Upstream: PointerDict(db, module, key, default=None)
    if args.len() >= 3
        && first.hasattr("get")?
        && first.hasattr("set")?
        && args.get_item(1).map(|v| v.is_instance_of::<PyString>()).unwrap_or(false)
        && args.get_item(2).map(|v| v.is_instance_of::<PyString>()).unwrap_or(false)
    {
        let owner: String = args.get_item(1)?.extract()?;
        let key: String = args.get_item(2)?.extract()?;
        let default = args
            .get_item(3)
            .map(|v| v.unbind())
            .unwrap_or_else(|_| empty());
        let initial = first
            .call_method1("get", (owner.clone(), key.clone(), default.clone_ref(py)))?
            .unbind();
        let initial = if initial.bind(py).is_none() { default } else { initial };
        let save = Py::new(
            py,
            DbSaveCallback {
                store: None,
                db: Some(first.unbind()),
                owner,
                key,
            },
        )?
        .into_any();
        if args.len() > 4 && item_type.is_none() {
            item_type = Some(args.get_item(4)?.unbind());
        }
        return Ok((Some(save), initial, item_type));
    }
    // Sidecar/FTG: PointerDict(setter, initial[, item_type])
    if first.is_callable()
        && !first.is_instance_of::<PyDict>()
        && !first.is_instance_of::<PyList>()
    {
        let initial = args
            .get_item(1)
            .map(|v| v.unbind())
            .unwrap_or_else(|_| empty());
        let initial = if initial.bind(py).is_none() { empty() } else { initial };
        if args.len() > 2 && item_type.is_none() {
            item_type = Some(args.get_item(2)?.unbind());
        }
        return Ok((Some(first.unbind()), initial, item_type));
    }
    // Standalone: PointerDict(initial)
    Ok((None, first.unbind(), item_type))
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = PyDict)]
pub struct PointerDict {
    save: Option<Py<PyAny>>,
    item_type: Option<Py<PyAny>>,
}

impl PointerDict {
    fn snapshot(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        unwrap_nested(py, slf.as_super().as_any())
    }
    fn save_now(slf: &Bound<'_, Self>) -> PyResult<()> {
        let py = slf.py();
        let snapshot = Self::snapshot(slf)?;
        let save = slf.borrow().save.as_ref().map(|s| s.clone_ref(py));
        call_save(py, &save, snapshot);
        Ok(())
    }
    fn wrap_value(
        slf: &Bound<'_, Self>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let item_type = slf.borrow().item_type.as_ref().map(|t| t.clone_ref(py));
        let converted = convert_item(py, &item_type, value)?;
        let parent_save = parent_save_for(py, slf.as_any())?;
        wrap_nested(py, converted.bind(py).clone(), &parent_save)
    }
    pub fn from_store(
        py: Python<'_>,
        store: DbStore,
        owner: String,
        key: String,
        initial: Bound<'_, PyAny>,
        item_type: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let save = Py::new(
            py,
            DbSaveCallback { store: Some(store), db: None, owner, key },
        )?
        .into_any();
        let obj = Py::new(py, PointerDict { save: Some(save), item_type })?;
        let bound = obj.bind(py);
        if let Ok(dict) = initial.cast::<PyDict>() {
            for (k, v) in dict.iter() {
                let wrapped = Self::wrap_value(bound, v)?;
                bound.as_super().set_item(k, wrapped)?;
            }
        }
        Ok(obj.into_any())
    }
}

#[pymethods]
impl PointerDict {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self { save: None, item_type: None }
    }

    #[pyo3(signature = (*args, **kwargs))]
    fn __init__(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let py = slf.py();
        let (save, initial, item_type) = parse_pointer_args(py, args, kwargs, true)?;
        {
            let mut borrowed = slf.borrow_mut();
            borrowed.save = save;
            borrowed.item_type = item_type;
        }
        slf.as_super().clear();
        if let Ok(dict) = initial.bind(py).cast::<PyDict>() {
            for (k, v) in dict.iter() {
                let wrapped = Self::wrap_value(&slf, v)?;
                slf.as_super().set_item(k, wrapped)?;
            }
        }
        Ok(())
    }

    fn _save(slf: Bound<'_, Self>) -> PyResult<()> {
        Self::save_now(&slf)
    }

    #[getter]
    fn data(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::snapshot(&slf)
    }
    #[setter]
    fn set_data(slf: Bound<'_, Self>, value: Bound<'_, PyAny>) -> PyResult<()> {
        slf.as_super().clear();
        if let Ok(dict) = value.cast::<PyDict>() {
            for (k, v) in dict.iter() {
                let wrapped = Self::wrap_value(&slf, v)?;
                slf.as_super().set_item(k, wrapped)?;
            }
        }
        Self::save_now(&slf)
    }
    fn todict(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::snapshot(&slf)
    }
    fn copy(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::snapshot(&slf)
    }

    fn __setitem__(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let wrapped = Self::wrap_value(&slf, value)?;
        slf.as_super().set_item(key, wrapped)?;
        Self::save_now(&slf)
    }
    fn __delitem__(slf: Bound<'_, Self>, key: Py<PyAny>) -> PyResult<()> {
        slf.as_super().del_item(key)?;
        Self::save_now(&slf)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn update(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let py = slf.py();
        let merged = PyDict::new(py);
        merged.call_method("update", args, kwargs)?;
        for (k, v) in merged.iter() {
            let wrapped = Self::wrap_value(&slf, v)?;
            slf.as_super().set_item(k, wrapped)?;
        }
        Self::save_now(&slf)
    }
    #[pyo3(name = "__ior__")]
    fn ior(slf: Bound<'_, Self>, other: Bound<'_, PyAny>) -> PyResult<()> {
        let py = slf.py();
        let args = PyTuple::new(py, [other])?;
        Self::update(slf.clone(), &args, None)?;
        Ok(())
    }
    #[pyo3(signature = (key, default=None))]
    fn setdefault(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        default: Option<Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        if let Ok(Some(existing)) = slf.as_super().get_item(key.clone_ref(py)) {
            return Ok(existing.unbind());
        }
        let value = default.unwrap_or_else(|| py.None().bind(py).clone());
        let wrapped = Self::wrap_value(&slf, value)?;
        slf.as_super().set_item(key, wrapped.clone_ref(py))?;
        Self::save_now(&slf)?;
        Ok(wrapped)
    }
    #[pyo3(signature = (key, *args))]
    fn pop(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        args: &Bound<'_, PyTuple>,
    ) -> PyResult<Py<PyAny>> {
        let existed = slf.as_super().contains(key.clone_ref(slf.py()))?;
        let mut call_args = vec![key];
        call_args.extend(args.iter().map(|a| a.unbind()));
        let result = slf
            .as_super()
            .call_method1("pop", PyTuple::new(slf.py(), call_args)?)?;
        if existed {
            Self::save_now(&slf)?;
        }
        Ok(result.unbind())
    }
    fn popitem(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let result = slf.as_super().call_method0("popitem")?;
        Self::save_now(&slf)?;
        Ok(result.unbind())
    }
    fn clear(slf: Bound<'_, Self>) -> PyResult<()> {
        slf.as_super().clear();
        Self::save_now(&slf)
    }
    fn __repr__(slf: Bound<'_, Self>) -> PyResult<String> {
        Ok(format!("PointerDict({})", slf.as_super().repr()?))
    }
    fn __str__(slf: Bound<'_, Self>) -> PyResult<String> {
        Self::__repr__(slf)
    }
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = PyList)]
pub struct PointerList {
    save: Option<Py<PyAny>>,
    item_type: Option<Py<PyAny>>,
}

impl PointerList {
    fn snapshot(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        unwrap_nested(py, slf.as_super().as_any())
    }
    fn save_now(slf: &Bound<'_, Self>) -> PyResult<()> {
        let py = slf.py();
        let snapshot = Self::snapshot(slf)?;
        let save = slf.borrow().save.as_ref().map(|s| s.clone_ref(py));
        call_save(py, &save, snapshot);
        Ok(())
    }
    fn wrap_value(
        slf: &Bound<'_, Self>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let item_type = slf.borrow().item_type.as_ref().map(|t| t.clone_ref(py));
        let converted = convert_item(py, &item_type, value)?;
        let parent_save = parent_save_for(py, slf.as_any())?;
        wrap_nested(py, converted.bind(py).clone(), &parent_save)
    }
    pub fn from_store(
        py: Python<'_>,
        store: DbStore,
        owner: String,
        key: String,
        initial: Bound<'_, PyAny>,
        item_type: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let save = Py::new(
            py,
            DbSaveCallback { store: Some(store), db: None, owner, key },
        )?
        .into_any();
        let obj = Py::new(py, PointerList { save: Some(save), item_type })?;
        let bound = obj.bind(py);
        if let Ok(list) = initial.cast::<PyList>() {
            for item in list.iter() {
                let wrapped = Self::wrap_value(bound, item)?;
                bound.as_super().append(wrapped)?;
            }
        }
        Ok(obj.into_any())
    }
}

#[pymethods]
impl PointerList {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self { save: None, item_type: None }
    }

    #[pyo3(signature = (*args, **kwargs))]
    fn __init__(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let py = slf.py();
        let (save, initial, item_type) = parse_pointer_args(py, args, kwargs, false)?;
        {
            let mut borrowed = slf.borrow_mut();
            borrowed.save = save;
            borrowed.item_type = item_type;
        }
        slf.as_super().call_method0("clear")?;
        if let Ok(list) = initial.bind(py).cast::<PyList>() {
            for item in list.iter() {
                let wrapped = Self::wrap_value(&slf, item)?;
                slf.as_super().append(wrapped)?;
            }
        } else if let Ok(tuple) = initial.bind(py).cast::<PyTuple>() {
            for item in tuple.iter() {
                let wrapped = Self::wrap_value(&slf, item)?;
                slf.as_super().append(wrapped)?;
            }
        }
        Ok(())
    }

    fn _save(slf: Bound<'_, Self>) -> PyResult<()> {
        Self::save_now(&slf)
    }
    #[getter]
    fn data(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::snapshot(&slf)
    }
    #[setter]
    fn set_data(slf: Bound<'_, Self>, value: Bound<'_, PyAny>) -> PyResult<()> {
        slf.as_super().call_method0("clear")?;
        for item in value.try_iter()? {
            let wrapped = Self::wrap_value(&slf, item?)?;
            slf.as_super().append(wrapped)?;
        }
        Self::save_now(&slf)
    }
    fn tolist(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::snapshot(&slf)
    }
    fn copy(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::snapshot(&slf)
    }

    fn append(slf: Bound<'_, Self>, value: Bound<'_, PyAny>) -> PyResult<()> {
        let wrapped = Self::wrap_value(&slf, value)?;
        slf.as_super().append(wrapped)?;
        Self::save_now(&slf)
    }
    fn extend(slf: Bound<'_, Self>, values: Bound<'_, PyAny>) -> PyResult<()> {
        for item in values.try_iter()? {
            let wrapped = Self::wrap_value(&slf, item?)?;
            slf.as_super().append(wrapped)?;
        }
        Self::save_now(&slf)
    }
    fn insert(
        slf: Bound<'_, Self>,
        index: isize,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let wrapped = Self::wrap_value(&slf, value)?;
        slf.as_super().call_method1("insert", (index, wrapped))?;
        Self::save_now(&slf)
    }
    fn remove(slf: Bound<'_, Self>, value: Py<PyAny>) -> PyResult<()> {
        slf.as_super().call_method1("remove", (value,))?;
        Self::save_now(&slf)
    }
    #[pyo3(signature = (index=-1))]
    fn pop(slf: Bound<'_, Self>, index: isize) -> PyResult<Py<PyAny>> {
        let result = slf.as_super().call_method1("pop", (index,))?;
        Self::save_now(&slf)?;
        Ok(result.unbind())
    }
    fn clear(slf: Bound<'_, Self>) -> PyResult<()> {
        slf.as_super().call_method0("clear")?;
        Self::save_now(&slf)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn sort(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        slf.as_super().call_method("sort", args, kwargs)?;
        Self::save_now(&slf)
    }
    fn reverse(slf: Bound<'_, Self>) -> PyResult<()> {
        slf.as_super().call_method0("reverse")?;
        Self::save_now(&slf)
    }
    fn __setitem__(
        slf: Bound<'_, Self>,
        index: Bound<'_, PyAny>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let is_slice = index
            .get_type()
            .getattr("__name__")
            .and_then(|n| n.extract::<String>())
            .map(|n| n == "slice")
            .unwrap_or(false);
        if is_slice {
            let wrapped = PyList::empty(py);
            for item in value.try_iter()? {
                wrapped.append(Self::wrap_value(&slf, item?)?)?;
            }
            slf.as_super().as_any().set_item(index, wrapped)?;
        } else {
            let wrapped = Self::wrap_value(&slf, value)?;
            slf.as_super().as_any().set_item(index, wrapped)?;
        }
        Self::save_now(&slf)
    }
    fn __delitem__(slf: Bound<'_, Self>, index: Bound<'_, PyAny>) -> PyResult<()> {
        slf.as_super().as_any().del_item(index)?;
        Self::save_now(&slf)
    }
    #[pyo3(name = "__iadd__")]
    fn iadd(
        slf: Bound<'_, Self>,
        values: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        Self::extend(slf.clone(), values)?;
        Ok(())
    }
    #[pyo3(name = "__imul__")]
    fn imul(slf: Bound<'_, Self>, count: isize) -> PyResult<()> {
        let py = slf.py();
        let plain = Self::snapshot(&slf)?;
        slf.as_super().call_method0("clear")?;
        if count > 0 {
            if let Ok(list) = plain.bind(py).cast::<PyList>() {
                for _ in 0..count {
                    for item in list.iter() {
                        // Deep copy per repeat: aliased nested
                        // containers would mutate every copy.
                        let copied = unwrap_nested(py, &item)?;
                        let wrapped =
                            Self::wrap_value(&slf, copied.bind(py).clone())?;
                        slf.as_super().append(wrapped)?;
                    }
                }
            }
        }
        Self::save_now(&slf)?;
        Ok(())
    }
    fn __repr__(slf: Bound<'_, Self>) -> PyResult<String> {
        Ok(format!("PointerList({})", slf.as_super().repr()?))
    }
    fn __str__(slf: Bound<'_, Self>) -> PyResult<String> {
        Self::__repr__(slf)
    }
}

/// Nested dict inside a pointer: mutations save the parent.
#[pyclass(module = "rcub_rust_compat", subclass, extends = PyDict, name = "NestedPointerDict")]
pub struct NestedPointerDict {
    parent_save: Py<PyAny>,
}

impl NestedPointerDict {
    fn save_now(&self, py: Python<'_>) {
        let _ = self.parent_save.bind(py).call0();
    }
    fn wrap(
        slf: &Bound<'_, Self>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let parent_save = slf.borrow().parent_save.clone_ref(py);
        wrap_nested(py, value, &parent_save)
    }
}

#[pymethods]
impl NestedPointerDict {
    #[new]
    #[pyo3(signature = (data=None, save=None))]
    fn new(py: Python<'_>, data: Option<Py<PyAny>>, save: Option<Py<PyAny>>) -> Self {
        let _ = data;
        Self { parent_save: save.unwrap_or_else(|| py.None()) }
    }
    #[pyo3(signature = (data=None, save=None))]
    fn __init__(
        slf: Bound<'_, Self>,
        data: Option<Bound<'_, PyAny>>,
        save: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        if let Some(save) = save {
            slf.borrow_mut().parent_save = save;
        }
        slf.as_super().clear();
        if let Some(data) = data {
            if let Ok(dict) = data.cast::<PyDict>() {
                for (k, v) in dict.iter() {
                    let wrapped = Self::wrap(&slf, v)?;
                    slf.as_super().set_item(k, wrapped)?;
                }
            }
        }
        Ok(())
    }
    fn __setitem__(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let wrapped = Self::wrap(&slf, value)?;
        slf.as_super().set_item(key, wrapped)?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    fn __delitem__(slf: Bound<'_, Self>, key: Py<PyAny>) -> PyResult<()> {
        slf.as_super().del_item(key)?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn update(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let merged = PyDict::new(slf.py());
        merged.call_method("update", args, kwargs)?;
        for (k, v) in merged.iter() {
            let wrapped = Self::wrap(&slf, v)?;
            slf.as_super().set_item(k, wrapped)?;
        }
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    #[pyo3(name = "__ior__")]
    fn ior(slf: Bound<'_, Self>, other: Bound<'_, PyAny>) -> PyResult<()> {
        let args = PyTuple::new(slf.py(), [other])?;
        Self::update(slf.clone(), &args, None)?;
        Ok(())
    }
    #[pyo3(signature = (key, default=None))]
    fn setdefault(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        default: Option<Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        if let Ok(Some(existing)) = slf.as_super().get_item(key.clone_ref(py)) {
            return Ok(existing.unbind());
        }
        let value = default.unwrap_or_else(|| py.None().bind(py).clone());
        let wrapped = Self::wrap(&slf, value)?;
        slf.as_super().set_item(key, wrapped.clone_ref(py))?;
        slf.borrow().save_now(py);
        Ok(wrapped)
    }
    #[pyo3(signature = (key, *args))]
    fn pop(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        args: &Bound<'_, PyTuple>,
    ) -> PyResult<Py<PyAny>> {
        let existed = slf.as_super().contains(key.clone_ref(slf.py()))?;
        let mut call_args = vec![key];
        call_args.extend(args.iter().map(|a| a.unbind()));
        let result = slf
            .as_super()
            .call_method1("pop", PyTuple::new(slf.py(), call_args)?)?;
        if existed {
            slf.borrow().save_now(slf.py());
        }
        Ok(result.unbind())
    }
    fn popitem(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let result = slf.as_super().call_method0("popitem")?;
        slf.borrow().save_now(slf.py());
        Ok(result.unbind())
    }
    fn clear(slf: Bound<'_, Self>) -> PyResult<()> {
        slf.as_super().clear();
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    fn copy(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        unwrap_nested(slf.py(), slf.as_super().as_any())
    }
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = PyList, name = "NestedPointerList")]
pub struct NestedPointerList {
    parent_save: Py<PyAny>,
}

impl NestedPointerList {
    fn save_now(&self, py: Python<'_>) {
        let _ = self.parent_save.bind(py).call0();
    }
    fn wrap(
        slf: &Bound<'_, Self>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let parent_save = slf.borrow().parent_save.clone_ref(py);
        wrap_nested(py, value, &parent_save)
    }
}

#[pymethods]
impl NestedPointerList {
    #[new]
    #[pyo3(signature = (data=None, save=None))]
    fn new(py: Python<'_>, data: Option<Py<PyAny>>, save: Option<Py<PyAny>>) -> Self {
        let _ = data;
        Self { parent_save: save.unwrap_or_else(|| py.None()) }
    }
    #[pyo3(signature = (data=None, save=None))]
    fn __init__(
        slf: Bound<'_, Self>,
        data: Option<Bound<'_, PyAny>>,
        save: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        if let Some(save) = save {
            slf.borrow_mut().parent_save = save;
        }
        slf.as_super().call_method0("clear")?;
        if let Some(data) = data {
            for item in data.try_iter()? {
                let wrapped = Self::wrap(&slf, item?)?;
                slf.as_super().append(wrapped)?;
            }
        }
        Ok(())
    }
    fn append(slf: Bound<'_, Self>, value: Bound<'_, PyAny>) -> PyResult<()> {
        let wrapped = Self::wrap(&slf, value)?;
        slf.as_super().append(wrapped)?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    fn extend(slf: Bound<'_, Self>, values: Bound<'_, PyAny>) -> PyResult<()> {
        for item in values.try_iter()? {
            let wrapped = Self::wrap(&slf, item?)?;
            slf.as_super().append(wrapped)?;
        }
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    fn insert(
        slf: Bound<'_, Self>,
        index: isize,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let wrapped = Self::wrap(&slf, value)?;
        slf.as_super().call_method1("insert", (index, wrapped))?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    fn remove(slf: Bound<'_, Self>, value: Py<PyAny>) -> PyResult<()> {
        slf.as_super().call_method1("remove", (value,))?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    #[pyo3(signature = (index=-1))]
    fn pop(slf: Bound<'_, Self>, index: isize) -> PyResult<Py<PyAny>> {
        let result = slf.as_super().call_method1("pop", (index,))?;
        slf.borrow().save_now(slf.py());
        Ok(result.unbind())
    }
    fn clear(slf: Bound<'_, Self>) -> PyResult<()> {
        slf.as_super().call_method0("clear")?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn sort(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        slf.as_super().call_method("sort", args, kwargs)?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    fn reverse(slf: Bound<'_, Self>) -> PyResult<()> {
        slf.as_super().call_method0("reverse")?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    fn __setitem__(
        slf: Bound<'_, Self>,
        index: Bound<'_, PyAny>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let is_slice = index
            .get_type()
            .getattr("__name__")
            .and_then(|n| n.extract::<String>())
            .map(|n| n == "slice")
            .unwrap_or(false);
        if is_slice {
            let wrapped = PyList::empty(py);
            for item in value.try_iter()? {
                wrapped.append(Self::wrap(&slf, item?)?)?;
            }
            slf.as_super().as_any().set_item(index, wrapped)?;
        } else {
            let wrapped = Self::wrap(&slf, value)?;
            slf.as_super().as_any().set_item(index, wrapped)?;
        }
        slf.borrow().save_now(py);
        Ok(())
    }
    fn __delitem__(slf: Bound<'_, Self>, index: Bound<'_, PyAny>) -> PyResult<()> {
        slf.as_super().as_any().del_item(index)?;
        slf.borrow().save_now(slf.py());
        Ok(())
    }
    #[pyo3(name = "__iadd__")]
    fn iadd(
        slf: Bound<'_, Self>,
        values: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        Self::extend(slf.clone(), values)?;
        Ok(())
    }
    #[pyo3(name = "__imul__")]
    fn imul(slf: Bound<'_, Self>, count: isize) -> PyResult<()> {
        let py = slf.py();
        let plain = unwrap_nested(py, slf.as_super().as_any())?;
        slf.as_super().call_method0("clear")?;
        if count > 0 {
            if let Ok(list) = plain.bind(py).cast::<PyList>() {
                for _ in 0..count {
                    for item in list.iter() {
                        let copied = unwrap_nested(py, &item)?;
                        let wrapped = Self::wrap(&slf, copied.bind(py).clone())?;
                        slf.as_super().append(wrapped)?;
                    }
                }
            }
        }
        slf.borrow().save_now(py);
        Ok(())
    }
    fn copy(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        unwrap_nested(slf.py(), slf.as_super().as_any())
    }
}

/// pointers.BaseSerializingMiddlewareDict: wraps a PointerDict,
/// serialize/deserialize are the subclass's job (upstream shape).
#[pyclass(module = "rcub_rust_compat", subclass)]
pub struct BaseSerializingMiddlewareDict {
    pointer: Option<Py<PyAny>>,
}

impl BaseSerializingMiddlewareDict {
    fn pointer(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.pointer
            .as_ref()
            .map(|p| p.clone_ref(py))
            .ok_or_else(|| PyValueError::new_err("middleware has no pointer"))
    }
    fn call_hook(
        slf: &Bound<'_, Self>,
        hook: &str,
        value: Py<PyAny>,
    ) -> PyResult<Py<PyAny>> {
        // Dispatch through the instance so Python/Rust subclass
        // overrides win over the base NotImplementedError.
        Ok(slf.getattr(hook)?.call1((value,))?.unbind())
    }
}

#[pymethods]
impl BaseSerializingMiddlewareDict {
    #[new]
    #[pyo3(signature = (pointer=None))]
    fn new(pointer: Option<Py<PyAny>>) -> Self {
        Self { pointer }
    }
    #[pyo3(signature = (pointer=None))]
    fn __init__(&mut self, pointer: Option<Py<PyAny>>) {
        if pointer.is_some() {
            self.pointer = pointer;
        }
    }
    #[getter]
    fn _pointer(&self, py: Python<'_>) -> Py<PyAny> {
        self.pointer
            .as_ref()
            .map(|p| p.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    fn serialize(&self, _item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        Err(PyNotImplementedError::new_err("serialize"))
    }
    fn deserialize(&self, _item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        Err(PyNotImplementedError::new_err("deserialize"))
    }
    fn __getitem__(slf: Bound<'_, Self>, key: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let raw = pointer.bind(py).get_item(key)?.unbind();
        Self::call_hook(&slf, "deserialize", raw)
    }
    fn __setitem__(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        value: Py<PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let serialized = Self::call_hook(&slf, "serialize", value)?;
        let pointer = slf.borrow().pointer(py)?;
        pointer.bind(py).set_item(key, serialized)?;
        Ok(())
    }
    fn __delitem__(&self, py: Python<'_>, key: Py<PyAny>) -> PyResult<()> {
        self.pointer(py)?.bind(py).del_item(key)
    }
    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        self.pointer(py)?.bind(py).len()
    }
    fn __contains__(&self, py: Python<'_>, key: Py<PyAny>) -> PyResult<bool> {
        self.pointer(py)?.bind(py).contains(key)
    }
    fn __iter__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let out = PyList::empty(py);
        let items = pointer.bind(py).call_method0("items")?;
        for pair in items.try_iter()? {
            let pair = pair?;
            let key = pair.get_item(0)?.unbind();
            let raw = pair.get_item(1)?.unbind();
            let value = Self::call_hook(&slf, "deserialize", raw)?;
            out.append((key, value))?;
        }
        Ok(out.call_method0("__iter__")?.unbind())
    }
    #[pyo3(signature = (key, default=None))]
    fn get(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        if pointer.bind(py).contains(key.clone_ref(py))? {
            let raw = pointer.bind(py).get_item(key)?.unbind();
            Self::call_hook(&slf, "deserialize", raw)
        } else {
            Ok(default.unwrap_or_else(|| py.None()))
        }
    }
    #[pyo3(signature = (key, default=None))]
    fn setdefault(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        if pointer.bind(py).contains(key.clone_ref(py))? {
            let raw = pointer.bind(py).get_item(key)?.unbind();
            return Self::call_hook(&slf, "deserialize", raw);
        }
        let serialized = Self::call_hook(
            &slf,
            "serialize",
            default.unwrap_or_else(|| py.None()),
        )?;
        pointer
            .bind(py)
            .set_item(key, serialized.clone_ref(py))?;
        Self::call_hook(&slf, "deserialize", serialized)
    }
    fn pop(slf: Bound<'_, Self>, key: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let raw = pointer.bind(py).call_method1("pop", (key,))?.unbind();
        Self::call_hook(&slf, "deserialize", raw)
    }
    fn popitem(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let raw = pointer.bind(py).call_method0("popitem")?.unbind();
        Self::call_hook(&slf, "deserialize", raw)
    }
    fn clear(&self, py: Python<'_>) -> PyResult<()> {
        self.pointer(py)?.bind(py).call_method0("clear")?;
        Ok(())
    }
    fn keys(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(self.pointer(py)?.bind(py).call_method0("keys")?.unbind())
    }
    fn values(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let out = PyList::empty(py);
        for raw in pointer.bind(py).call_method0("values")?.try_iter()? {
            out.append(Self::call_hook(&slf, "deserialize", raw?.unbind())?)?;
        }
        Ok(out.into_any().unbind())
    }
    fn items(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let out = PyList::empty(py);
        for pair in pointer.bind(py).call_method0("items")?.try_iter()? {
            let pair = pair?;
            let key = pair.get_item(0)?.unbind();
            let raw = pair.get_item(1)?.unbind();
            out.append((key, Self::call_hook(&slf, "deserialize", raw)?))?;
        }
        Ok(out.into_any().unbind())
    }
    fn todict(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let out = PyDict::new(py);
        for pair in Self::items(slf)?.bind(py).cast::<PyList>()?.iter() {
            out.set_item(pair.get_item(0)?, pair.get_item(1)?)?;
        }
        Ok(out.into_any().unbind())
    }
    fn __repr__(slf: Bound<'_, Self>) -> PyResult<String> {
        let py = slf.py();
        let name = slf
            .get_type()
            .getattr("__name__")
            .and_then(|n| n.extract::<String>())
            .unwrap_or_else(|_| "MiddlewareDict".into());
        let pointer = slf.borrow().pointer(py)?;
        Ok(format!("{name}({})", pointer.bind(py).repr()?))
    }
    fn __str__(slf: Bound<'_, Self>) -> PyResult<String> {
        Self::__repr__(slf)
    }
}

#[pyclass(module = "rcub_rust_compat", subclass)]
pub struct BaseSerializingMiddlewareList {
    pointer: Option<Py<PyAny>>,
}

impl BaseSerializingMiddlewareList {
    fn pointer(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.pointer
            .as_ref()
            .map(|p| p.clone_ref(py))
            .ok_or_else(|| PyValueError::new_err("middleware has no pointer"))
    }
    fn call_hook(
        slf: &Bound<'_, Self>,
        hook: &str,
        value: Py<PyAny>,
    ) -> PyResult<Py<PyAny>> {
        Ok(slf.getattr(hook)?.call1((value,))?.unbind())
    }
}

#[pymethods]
impl BaseSerializingMiddlewareList {
    #[new]
    #[pyo3(signature = (pointer=None))]
    fn new(pointer: Option<Py<PyAny>>) -> Self {
        Self { pointer }
    }
    #[pyo3(signature = (pointer=None))]
    fn __init__(&mut self, pointer: Option<Py<PyAny>>) {
        if pointer.is_some() {
            self.pointer = pointer;
        }
    }
    #[getter]
    fn _pointer(&self, py: Python<'_>) -> Py<PyAny> {
        self.pointer
            .as_ref()
            .map(|p| p.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    fn serialize(&self, _item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        Err(PyNotImplementedError::new_err("serialize"))
    }
    fn deserialize(&self, _item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        Err(PyNotImplementedError::new_err("deserialize"))
    }
    fn append(slf: Bound<'_, Self>, item: Py<PyAny>) -> PyResult<()> {
        let py = slf.py();
        let serialized = Self::call_hook(&slf, "serialize", item)?;
        let pointer = slf.borrow().pointer(py)?;
        pointer.bind(py).call_method1("append", (serialized,))?;
        Ok(())
    }
    fn extend(slf: Bound<'_, Self>, items: Bound<'_, PyAny>) -> PyResult<()> {
        let py = slf.py();
        let serialized = PyList::empty(py);
        for item in items.try_iter()? {
            serialized.append(Self::call_hook(&slf, "serialize", item?.unbind())?)?;
        }
        let pointer = slf.borrow().pointer(py)?;
        pointer.bind(py).call_method1("extend", (serialized,))?;
        Ok(())
    }
    fn insert(
        slf: Bound<'_, Self>,
        index: isize,
        item: Py<PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let serialized = Self::call_hook(&slf, "serialize", item)?;
        let pointer = slf.borrow().pointer(py)?;
        pointer.bind(py).call_method1("insert", (index, serialized))?;
        Ok(())
    }
    fn remove(slf: Bound<'_, Self>, item: Py<PyAny>) -> PyResult<()> {
        let py = slf.py();
        let serialized = Self::call_hook(&slf, "serialize", item)?;
        let pointer = slf.borrow().pointer(py)?;
        pointer.bind(py).call_method1("remove", (serialized,))?;
        Ok(())
    }
    #[pyo3(signature = (index=-1))]
    fn pop(slf: Bound<'_, Self>, index: isize) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let raw = pointer.bind(py).call_method1("pop", (index,))?.unbind();
        Self::call_hook(&slf, "deserialize", raw)
    }
    fn clear(&self, py: Python<'_>) -> PyResult<()> {
        self.pointer(py)?.bind(py).call_method0("clear")?;
        Ok(())
    }
    fn __getitem__(slf: Bound<'_, Self>, key: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let raw = pointer.bind(py).get_item(key)?;
        if let Ok(list) = raw.cast::<PyList>() {
            let out = PyList::empty(py);
            for item in list.iter() {
                out.append(Self::call_hook(&slf, "deserialize", item.unbind())?)?;
            }
            return Ok(out.into_any().unbind());
        }
        Self::call_hook(&slf, "deserialize", raw.unbind())
    }
    fn __setitem__(
        slf: Bound<'_, Self>,
        key: Py<PyAny>,
        value: Py<PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let serialized = Self::call_hook(&slf, "serialize", value)?;
        let pointer = slf.borrow().pointer(py)?;
        pointer.bind(py).set_item(key, serialized)?;
        Ok(())
    }
    fn __delitem__(&self, py: Python<'_>, key: Py<PyAny>) -> PyResult<()> {
        self.pointer(py)?.bind(py).del_item(key)
    }
    fn __len__(&self, py: Python<'_>) -> PyResult<usize> {
        self.pointer(py)?.bind(py).len()
    }
    fn __contains__(slf: Bound<'_, Self>, item: Py<PyAny>) -> PyResult<bool> {
        let py = slf.py();
        let serialized = Self::call_hook(&slf, "serialize", item)?;
        let pointer = slf.borrow().pointer(py)?;
        pointer.bind(py).contains(serialized)
    }
    fn __iter__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let out = Self::tolist(slf)?;
        Ok(out.bind(py).call_method0("__iter__")?.unbind())
    }
    fn __reversed__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let out = Self::tolist(slf)?;
        let reversed = py.import("builtins")?.call_method1("reversed", (out,))?;
        Ok(reversed.unbind())
    }
    fn tolist(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pointer = slf.borrow().pointer(py)?;
        let out = PyList::empty(py);
        for raw in pointer.bind(py).try_iter()? {
            out.append(Self::call_hook(&slf, "deserialize", raw?.unbind())?)?;
        }
        Ok(out.into_any().unbind())
    }
    fn __repr__(slf: Bound<'_, Self>) -> PyResult<String> {
        let py = slf.py();
        let name = slf
            .get_type()
            .getattr("__name__")
            .and_then(|n| n.extract::<String>())
            .unwrap_or_else(|_| "MiddlewareList".into());
        let pointer = slf.borrow().pointer(py)?;
        Ok(format!("{name}({})", pointer.bind(py).repr()?))
    }
    fn __str__(slf: Bound<'_, Self>) -> PyResult<String> {
        Self::__repr__(slf)
    }
}

/// NamedTuple middleware: serialize _asdict(), deserialize
/// item_type(**item) (upstream pointers.py).
#[pyclass(module = "rcub_rust_compat", subclass, extends = BaseSerializingMiddlewareDict)]
pub struct NamedTupleMiddlewareDict {
    item_type: Option<Py<PyAny>>,
}

#[pymethods]
impl NamedTupleMiddlewareDict {
    #[new]
    #[pyo3(signature = (pointer=None, item_type=None))]
    fn new(
        pointer: Option<Py<PyAny>>,
        item_type: Option<Py<PyAny>>,
    ) -> (Self, BaseSerializingMiddlewareDict) {
        (Self { item_type }, BaseSerializingMiddlewareDict { pointer })
    }
    #[pyo3(signature = (pointer=None, item_type=None))]
    fn __init__(
        slf: Bound<'_, Self>,
        pointer: Option<Py<PyAny>>,
        item_type: Option<Py<PyAny>>,
    ) {
        if item_type.is_some() {
            slf.borrow_mut().item_type = item_type;
        }
        if pointer.is_some() {
            slf.as_super().borrow_mut().pointer = pointer;
        }
    }
    #[getter]
    fn _item_type(&self, py: Python<'_>) -> Py<PyAny> {
        self.item_type
            .as_ref()
            .map(|t| t.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    fn serialize(&self, py: Python<'_>, item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let item = item.bind(py);
        if let Ok(asdict) = item.getattr("_asdict") {
            return Ok(asdict.call0()?.unbind());
        }
        Ok(item.clone().unbind())
    }
    fn deserialize(&self, py: Python<'_>, item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let Some(item_type) = &self.item_type else {
            return Ok(item);
        };
        let item_bound = item.bind(py);
        if item_bound.is_instance(item_type.bind(py))? {
            return Ok(item);
        }
        if let Ok(dict) = item_bound.cast::<PyDict>() {
            return Ok(item_type.bind(py).call((), Some(dict))?.unbind());
        }
        Ok(item)
    }
}

#[pyclass(module = "rcub_rust_compat", subclass, extends = BaseSerializingMiddlewareList)]
pub struct NamedTupleMiddlewareList {
    item_type: Option<Py<PyAny>>,
}

#[pymethods]
impl NamedTupleMiddlewareList {
    #[new]
    #[pyo3(signature = (pointer=None, item_type=None))]
    fn new(
        pointer: Option<Py<PyAny>>,
        item_type: Option<Py<PyAny>>,
    ) -> (Self, BaseSerializingMiddlewareList) {
        (Self { item_type }, BaseSerializingMiddlewareList { pointer })
    }
    #[pyo3(signature = (pointer=None, item_type=None))]
    fn __init__(
        slf: Bound<'_, Self>,
        pointer: Option<Py<PyAny>>,
        item_type: Option<Py<PyAny>>,
    ) {
        if item_type.is_some() {
            slf.borrow_mut().item_type = item_type;
        }
        if pointer.is_some() {
            slf.as_super().borrow_mut().pointer = pointer;
        }
    }
    #[getter]
    fn _item_type(&self, py: Python<'_>) -> Py<PyAny> {
        self.item_type
            .as_ref()
            .map(|t| t.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    fn serialize(&self, py: Python<'_>, item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let item = item.bind(py);
        if let Ok(asdict) = item.getattr("_asdict") {
            return Ok(asdict.call0()?.unbind());
        }
        Ok(item.clone().unbind())
    }
    fn deserialize(&self, py: Python<'_>, item: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let Some(item_type) = &self.item_type else {
            return Ok(item);
        };
        let item_bound = item.bind(py);
        if item_bound.is_instance(item_type.bind(py))? {
            return Ok(item);
        }
        if let Ok(dict) = item_bound.cast::<PyDict>() {
            return Ok(item_type.bind(py).call((), Some(dict))?.unbind());
        }
        if let Ok(list) = item_bound.cast::<PyList>() {
            let args = PyTuple::new(py, list.iter())?;
            return Ok(item_type.bind(py).call1(args)?.unbind());
        }
        Ok(item)
    }
}

#[pyclass(module = "rcub_rust_compat")]
#[derive(Clone, Default)]
pub struct AllModules {
    pub modules: Arc<Mutex<Vec<Py<PyAny>>>>,
}

#[pymethods]
impl AllModules {
    #[new]
    fn new() -> Self { Self::default() }
    fn lookup(&self, py: Python<'_>, _name: String) -> Py<PyAny> { py.None() }
    #[pyo3(signature = (name, _default=None))]
    fn get(&self, py: Python<'_>, name: String, _default: Option<Py<PyAny>>) -> Py<PyAny> {
        self.lookup(py, name)
    }
    fn __iter__(slf: PyRef<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let list = PyList::empty(py);
        for m in slf.modules.lock().unwrap().iter() {
            list.append(m.clone_ref(py))?;
        }
        Ok(list.call_method0("__iter__")?.unbind())
    }
    fn __len__(&self) -> usize { self.modules.lock().unwrap().len() }
}

#[pyclass(module = "rcub_rust_compat")]
pub struct Strings {
    data: Py<PyAny>,
}

#[pymethods]
impl Strings {
    #[new]
    #[pyo3(signature = (*args, **_kwargs))]
    fn new(py: Python<'_>, args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> Self {
        // Strings(data) or MCUB Strings(kernel, data)
        let data = args
            .iter()
            .find(|a| a.is_instance_of::<PyDict>())
            .map(|a| a.unbind());
        Self { data: data.unwrap_or_else(|| PyDict::new(py).into_any().unbind()) }
    }
    fn __getitem__(&self, py: Python<'_>, key: &str) -> PyResult<Py<PyAny>> {
        let data = self.data.bind(py);
        if let Ok(v) = data.get_item(key) {
            return Ok(v.unbind());
        }
        for lang in ["ru", "en"] {
            if let Ok(sub) = data.get_item(lang) {
                if let Ok(v) = sub.get_item(key) {
                    return Ok(v.unbind());
                }
            }
        }
        Ok(key.into_pyobject(py)?.to_owned().into_any().unbind())
    }
    #[pyo3(signature = (key, default=None))]
    fn get(&self, py: Python<'_>, key: &str, default: Option<Py<PyAny>>) -> Py<PyAny> {
        self.__getitem__(py, key)
            .unwrap_or_else(|_| default.unwrap_or_else(|| py.None()))
    }
}

#[pyclass(module = "rcub_rust_compat")]
#[derive(Clone, Default)]
pub struct Translator;

#[pymethods]
impl Translator {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(_args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> Self { Self }
    #[pyo3(signature = (text, *_args, **_kwargs))]
    fn translate(&self, text: String, _args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> String { text }
    fn __call__(&self, text: String) -> String { text }
}

#[pyclass(module = "rcub_rust_compat")]
pub struct ConfigCategory {
    #[pyo3(get)]
    pub name: String,
    pub values: Vec<Py<PyAny>>,
}

#[pymethods]
impl ConfigCategory {
    #[new]
    #[pyo3(signature = (name, *values))]
    fn new(name: String, values: &Bound<'_, PyTuple>) -> Self {
        Self { name, values: values.iter().map(|v| v.unbind()).collect() }
    }
}

/// MCUB Register facade: command/watcher registration by owner module.
#[pyclass(module = "rcub_rust_compat")]
#[derive(Clone, Default)]
pub struct Register {
    pub commands: Arc<Mutex<Vec<String>>>,
    pub handlers: Arc<Mutex<HashMap<String, Py<PyAny>>>>,
}

#[pymethods]
impl Register {
    #[new]
    fn new() -> Self { Self::default() }
    #[pyo3(signature = (name, *args, **kwargs))]
    fn command(
        &self,
        py: Python<'_>,
        name: String,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = args;
        let alias = kwargs
            .and_then(|k| k.get_item("alias").ok().flatten())
            .and_then(|v| v.extract::<String>().ok());
        let handlers = self.handlers.clone();
        let commands = self.commands.clone();
        let decorator = RegisterDecorator { name, alias, handlers, commands };
        Ok(Py::new(py, decorator)?.into_any())
    }
    #[pyo3(signature = (name, *args, **kwargs))]
    fn guest_command(
        &self,
        py: Python<'_>,
        name: String,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        self.command(py, name, args, kwargs)
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn watcher(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (args, kwargs);
        Ok(Py::new(
            py,
            Decorator { kind: "watcher".into(), name: None },
        )?
        .into_any())
    }
    #[pyo3(signature = (handler, **_kwargs))]
    fn inline_temp(
        &self,
        handler: Py<PyAny>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> String {
        let id = format!("inline_temp_{}", self.handlers.lock().unwrap().len());
        self.handlers.lock().unwrap().insert(id.clone(), handler);
        id
    }
    #[pyo3(signature = (name, *_args, **_kwargs))]
    fn register_command(&self, name: String, _args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) {
        self.commands.lock().unwrap().push(name);
    }
    #[pyo3(signature = (name, *_args, **_kwargs))]
    fn unregister_command(&self, name: String, _args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) {
        self.commands.lock().unwrap().retain(|c| c != &name);
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn register_watcher(&self, _args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) {}
}

#[pyclass(module = "rcub_rust_compat")]
pub struct RegisterDecorator {
    name: String,
    alias: Option<String>,
    handlers: Arc<Mutex<HashMap<String, Py<PyAny>>>>,
    commands: Arc<Mutex<Vec<String>>>,
}

#[pymethods]
impl RegisterDecorator {
    fn __call__(&self, py: Python<'_>, func: Py<PyAny>) -> Py<PyAny> {
        self.handlers
            .lock()
            .unwrap()
            .insert(self.name.clone(), func.clone_ref(py));
        if let Some(alias) = &self.alias {
            self.handlers
                .lock()
                .unwrap()
                .insert(alias.clone(), func.clone_ref(py));
        }
        self.commands.lock().unwrap().push(self.name.clone());
        func
    }
}

/// Client surface handed to modules: every method is an RPC
/// action to the kernel ActionHandler (grammers), same kinds
/// and JSON shapes as the sidecar client. Without a handler
/// (unit harnesses) calls record edits/sends locally.
#[pyclass(module = "rcub_rust_compat")]
#[derive(Clone, Default)]
pub struct ClientProxy {
    pub edits: Arc<Mutex<Vec<String>>>,
    pub sends: Arc<Mutex<Vec<String>>>,
}

#[pymethods]
impl ClientProxy {
    #[new]
    fn new() -> Self { Self::default() }
    #[pyo3(signature = (chat_id, message_id, text, **kwargs))]
    fn edit_message(
        &self,
        py: Python<'_>,
        chat_id: Py<PyAny>,
        message_id: Py<PyAny>,
        text: String,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        if has_action_handler() {
            let args = PyTuple::new(
                py,
                [
                    chat_id.bind(py).clone().into_any(),
                    message_id.bind(py).clone().into_any(),
                    text.into_pyobject(py)?.into_any(),
                ],
            )?;
            return rpc_awaitable(py, "edit_message", &args, kwargs);
        }
        self.edits.lock().unwrap().push(text);
        Ok(AwaitableValue::new(py, true.into_pyobject(py)?.to_owned().into_any())?.into_any())
    }
    #[pyo3(signature = (chat_id, text, **kwargs))]
    fn send_message(
        &self,
        py: Python<'_>,
        chat_id: Py<PyAny>,
        text: String,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        if has_action_handler() {
            let args = PyTuple::new(
                py,
                [
                    chat_id.bind(py).clone().into_any(),
                    text.into_pyobject(py)?.into_any(),
                ],
            )?;
            return rpc_awaitable(py, "send_message", &args, kwargs);
        }
        self.sends.lock().unwrap().push(text);
        Ok(AwaitableValue::new(py, true.into_pyobject(py)?.to_owned().into_any())?.into_any())
    }
    #[pyo3(signature = (*args, **kwargs))]
    fn get_me(&self, py: Python<'_>, args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        if has_action_handler() {
            return rpc_awaitable(py, "get_me", args, kwargs);
        }
        Ok(AwaitableValue::none(py)?.into_any())
    }
    /// Raw TL request: await client(functions.X(...)) /
    /// await client(request_dict).
    #[pyo3(signature = (request, **kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        request: Py<PyAny>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let args = PyTuple::new(py, [request.bind(py).clone().into_any()])?;
        rpc_awaitable(py, "raw", &args, kwargs)
    }
    fn __getattr__(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        if name.starts_with('_') {
            return Err(PyAttributeError::new_err(name.to_string()));
        }
        Ok(Py::new(py, ClientMethod { kind: name.to_string() })?
            .into_any())
    }
}

/// Kernel object for MCUB register(kernel) modules.
#[pyclass(module = "rcub_rust_compat")]
pub struct KernelProxy {
    pub register: Py<Register>,
    pub client: Py<ClientProxy>,
    pub config_values: HashMap<String, Py<PyAny>>,
}

#[pymethods]
impl KernelProxy {
    #[new]
    fn new(py: Python<'_>) -> PyResult<Self> {
        Ok(Self {
            register: Py::new(py, Register::default())?,
            client: Py::new(py, ClientProxy::default())?,
            config_values: HashMap::new(),
        })
    }
    #[getter]
    fn register(&self, py: Python<'_>) -> Py<Register> {
        self.register.clone_ref(py)
    }
    #[getter]
    fn client(&self, py: Python<'_>) -> Py<ClientProxy> {
        self.client.clone_ref(py)
    }
    #[getter]
    fn bot_client(&self, py: Python<'_>) -> Py<ClientProxy> {
        self.client.clone_ref(py)
    }
    #[getter]
    fn logger(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let logging = PyModule::import(py, "logging")?;
        Ok(logging.call_method1("getLogger", ("rcub.kernel",))?.unbind())
    }
    #[getter]
    fn config(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(py);
        dict.set_item("language", "ru")?;
        Ok(dict.into_any().unbind())
    }
    #[getter]
    fn cache(&self, py: Python<'_>) -> PyResult<Py<Database>> {
        Py::new(py, Database::default())
    }
    #[getter]
    fn inline(&self, py: Python<'_>) -> PyResult<Py<InlineManager>> {
        Py::new(py, InlineManager::default())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn store_module_config_schema(&self, _args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) {}
    #[pyo3(signature = (name, defaults=None))]
    fn get_module_config(&self, py: Python<'_>, name: String, defaults: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
        let _ = name;
        let value = defaults.unwrap_or_else(|| PyDict::new(py).into_any().unbind());
        Ok(AwaitableValue::new(py, value.bind(py).clone())?.into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn save_module_config(&self, py: Python<'_>, _args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    #[pyo3(signature = (*_args, **_kwargs))]
    fn handle_error(&self, py: Python<'_>, _args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::none(py)?.into_any())
    }
    fn is_admin(&self, _user_id: i64) -> bool { true }
}

// ---------------------------------------------------------------------------
// Ataraxia Ethene: Role, Filter/filters, Guard/Grant/Place, Spec.
// Semantics from src/compats/ataraxia/ethene.py.
// ---------------------------------------------------------------------------

pub const ETHENE_ROLES: &[(&str, &str)] = &[
    ("EVERYONE", "everyone"),
    ("MEMBER", "member"),
    ("PM", "pm"),
    ("CREATOR", "creator"),
    ("ADMIN", "admin"),
    ("ADMIN_ADD_ADMINS", "admin:add_admins"),
    ("ADMIN_CHANGE_INFO", "admin:change_info"),
    ("ADMIN_BAN_USERS", "admin:ban_users"),
    ("ADMIN_DELETE_MESSAGES", "admin:delete_messages"),
    ("ADMIN_PIN_MESSAGES", "admin:pin_messages"),
    ("ADMIN_INVITE_USERS", "admin:invite_users"),
];

#[pyclass(module = "rcub_rust_compat", name = "Role")]
#[derive(Clone)]
pub struct Role {
    #[pyo3(get)]
    pub value: String,
    #[pyo3(get)]
    pub name: String,
}

impl Role {
    pub fn from_value(value: &str) -> Option<Self> {
        ETHENE_ROLES
            .iter()
            .find(|(_, v)| *v == value)
            .map(|(n, v)| Self {
                value: v.to_string(),
                name: n.to_string(),
            })
    }
}

#[pymethods]
impl Role {
    #[new]
    fn new(value: String) -> PyResult<Self> {
        Self::from_value(&value).ok_or_else(|| {
            PyValueError::new_err(format!("{value:?} is not a valid Role"))
        })
    }
    #[classattr]
    fn EVERYONE() -> Self {
        Self::from_value("everyone").unwrap()
    }
    #[classattr]
    fn MEMBER() -> Self {
        Self::from_value("member").unwrap()
    }
    #[classattr]
    fn PM() -> Self {
        Self::from_value("pm").unwrap()
    }
    #[classattr]
    fn CREATOR() -> Self {
        Self::from_value("creator").unwrap()
    }
    #[classattr]
    fn ADMIN() -> Self {
        Self::from_value("admin").unwrap()
    }
    #[classattr]
    fn ADMIN_ADD_ADMINS() -> Self {
        Self::from_value("admin:add_admins").unwrap()
    }
    #[classattr]
    fn ADMIN_CHANGE_INFO() -> Self {
        Self::from_value("admin:change_info").unwrap()
    }
    #[classattr]
    fn ADMIN_BAN_USERS() -> Self {
        Self::from_value("admin:ban_users").unwrap()
    }
    #[classattr]
    fn ADMIN_DELETE_MESSAGES() -> Self {
        Self::from_value("admin:delete_messages").unwrap()
    }
    #[classattr]
    fn ADMIN_PIN_MESSAGES() -> Self {
        Self::from_value("admin:pin_messages").unwrap()
    }
    #[classattr]
    fn ADMIN_INVITE_USERS() -> Self {
        Self::from_value("admin:invite_users").unwrap()
    }
    fn __str__(&self) -> String {
        self.value.clone()
    }
    fn __repr__(&self) -> String {
        format!("<Role.{}: '{}'>", self.name, self.value)
    }
    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        if let Ok(role) = other.extract::<PyRef<'_, Role>>() {
            return self.value == role.value;
        }
        other
            .extract::<String>()
            .map(|s| s == self.value)
            .unwrap_or(false)
    }
    fn __hash__(&self) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        self.value.hash(&mut hasher);
        hasher.finish()
    }
}

fn msg_attr<'py>(msg: &Bound<'py, PyAny>, name: &str) -> Option<Bound<'py, PyAny>> {
    msg.getattr(name).ok().filter(|v| !v.is_none())
}
fn msg_bool(msg: &Bound<'_, PyAny>, name: &str) -> bool {
    msg_attr(msg, name)
        .map(|v| v.is_truthy().unwrap_or(false))
        .unwrap_or(false)
}
fn msg_i64(msg: &Bound<'_, PyAny>, name: &str) -> Option<i64> {
    msg_attr(msg, name).and_then(|v| v.extract::<i64>().ok())
}
fn msg_text(msg: &Bound<'_, PyAny>) -> String {
    for name in ["raw_text", "text", "message"] {
        if let Some(value) = msg_attr(msg, name) {
            if let Ok(text) = value.extract::<String>() {
                if !text.is_empty() {
                    return text;
                }
            }
        }
    }
    String::new()
}
fn msg_mime(msg: &Bound<'_, PyAny>) -> String {
    if let Some(file) = msg_attr(msg, "file") {
        if let Some(mime) = msg_attr(&file, "mime_type") {
            if let Ok(text) = mime.extract::<String>() {
                return text;
            }
        }
    }
    for name in ["mime_type", "mime"] {
        if let Some(value) = msg_attr(msg, name) {
            if let Ok(text) = value.extract::<String>() {
                return text;
            }
        }
    }
    String::new()
}
pub fn bare_id(id: i64) -> i64 {
    let text = id.to_string();
    let digits = text.trim_start_matches('-');
    if digits.len() > 10 && digits.starts_with("100") {
        digits[3..].parse().unwrap_or(id)
    } else {
        id.abs()
    }
}

pub enum FilterNode {
    Leaf(String),
    Predicate(Py<PyAny>),
    Chat(Vec<i64>),
    User(Vec<i64>),
    Regex(Py<PyAny>),
    And(Box<FilterNode>, Box<FilterNode>),
    Or(Box<FilterNode>, Box<FilterNode>),
    Not(Box<FilterNode>),
}

impl FilterNode {
    fn clone_node(&self, py: Python<'_>) -> FilterNode {
        match self {
            FilterNode::Leaf(name) => FilterNode::Leaf(name.clone()),
            FilterNode::Predicate(p) => FilterNode::Predicate(p.clone_ref(py)),
            FilterNode::Chat(ids) => FilterNode::Chat(ids.clone()),
            FilterNode::User(ids) => FilterNode::User(ids.clone()),
            FilterNode::Regex(p) => FilterNode::Regex(p.clone_ref(py)),
            FilterNode::And(a, b) => {
                FilterNode::And(Box::new(a.clone_node(py)), Box::new(b.clone_node(py)))
            }
            FilterNode::Or(a, b) => {
                FilterNode::Or(Box::new(a.clone_node(py)), Box::new(b.clone_node(py)))
            }
            FilterNode::Not(a) => FilterNode::Not(Box::new(a.clone_node(py))),
        }
    }
    fn describe(&self) -> String {
        match self {
            FilterNode::Leaf(name) => name.clone(),
            FilterNode::Predicate(_) => "predicate".into(),
            FilterNode::Chat(ids) => format!("chat{ids:?}"),
            FilterNode::User(ids) => format!("user{ids:?}"),
            FilterNode::Regex(_) => "regex(...)".into(),
            FilterNode::And(a, b) => format!("({} & {})", a.describe(), b.describe()),
            FilterNode::Or(a, b) => format!("({} | {})", a.describe(), b.describe()),
            FilterNode::Not(a) => format!("~{}", a.describe()),
        }
    }
    fn eval(&self, py: Python<'_>, msg: &Bound<'_, PyAny>) -> PyResult<bool> {
        match self {
            FilterNode::Predicate(predicate) => {
                predicate.bind(py).call1((msg,))?.is_truthy()
            }
            FilterNode::Chat(ids) => {
                let chat = msg_i64(msg, "chat_id");
                Ok(chat
                    .map(|c| ids.iter().any(|id| bare_id(*id) == bare_id(c)))
                    .unwrap_or(false))
            }
            FilterNode::User(ids) => {
                let sender = msg_i64(msg, "sender_id");
                Ok(sender.map(|s| ids.contains(&s)).unwrap_or(false))
            }
            FilterNode::Regex(compiled) => {
                let text = msg_text(msg);
                let found = compiled.bind(py).call_method1("search", (text,))?;
                Ok(!found.is_none())
            }
            FilterNode::And(a, b) => Ok(a.eval(py, msg)? && b.eval(py, msg)?),
            FilterNode::Or(a, b) => Ok(a.eval(py, msg)? || b.eval(py, msg)?),
            FilterNode::Not(a) => Ok(!a.eval(py, msg)?),
            FilterNode::Leaf(name) => Ok(eval_leaf(name, msg)),
        }
    }
}

fn eval_leaf(name: &str, msg: &Bound<'_, PyAny>) -> bool {
    let mime = msg_mime(msg);
    match name {
        "out" => msg_bool(msg, "out") || msg_bool(msg, "outgoing"),
        "private" => {
            msg_bool(msg, "is_private")
                || (!msg_bool(msg, "is_group")
                    && !msg_bool(msg, "is_channel")
                    && msg_i64(msg, "chat_id").map(|c| c > 0).unwrap_or(false))
        }
        "group" => msg_bool(msg, "is_group"),
        "channel" => msg_bool(msg, "is_channel") && !msg_bool(msg, "is_group"),
        "text" => !msg_text(msg).is_empty(),
        "media" => {
            msg_attr(msg, "media").is_some()
                || msg_attr(msg, "photo").is_some()
                || msg_attr(msg, "document").is_some()
                || msg_attr(msg, "file").is_some()
        }
        "photo" => mime.starts_with("image/") || msg_attr(msg, "photo").is_some(),
        "video" => mime.starts_with("video/") || msg_attr(msg, "video").is_some(),
        "audio" => {
            mime.starts_with("audio/")
                || msg_attr(msg, "audio").is_some()
                || msg_attr(msg, "voice").is_some()
        }
        "document" => msg_attr(msg, "document").is_some() || msg_attr(msg, "file").is_some(),
        "sticker" => msg_attr(msg, "sticker").is_some(),
        "forwarded" => {
            msg_attr(msg, "fwd_from").is_some()
                || msg_attr(msg, "forward").is_some()
                || msg_bool(msg, "forwarded")
        }
        "reply" => {
            msg_attr(msg, "reply_to_msg_id").is_some()
                || msg_attr(msg, "reply_to").is_some()
                || msg_bool(msg, "is_reply")
        }
        "mentioned" => msg_bool(msg, "mentioned"),
        "via_bot" => msg_attr(msg, "via_bot_id").is_some() || msg_bool(msg, "via_bot"),
        "command" => {
            if msg_bool(msg, "is_command") {
                return true;
            }
            let text = msg_text(msg);
            let mut chars = text.chars();
            matches!(chars.next(), Some('.' | '/' | '!'))
                && chars.next().map(|c| c.is_alphanumeric() || c == '_').unwrap_or(false)
        }
        "editable" => {
            eval_leaf("out", msg)
                && !eval_leaf("forwarded", msg)
                && !eval_leaf("sticker", msg)
                && !eval_leaf("via_bot", msg)
        }
        _ => false,
    }
}

/// Ataraxia Ethene filter: combinable with & | ~, callable predicate.
#[pyclass(module = "rcub_rust_compat", name = "Filter")]
pub struct Filter {
    pub node: FilterNode,
}

impl Filter {
    pub fn leaf(name: &str) -> Self {
        Self {
            node: FilterNode::Leaf(name.to_string()),
        }
    }
}

#[pymethods]
impl Filter {
    #[new]
    #[pyo3(signature = (check=None))]
    fn new(py: Python<'_>, check: Option<Py<PyAny>>) -> PyResult<Self> {
        match check {
            None => Ok(Self::leaf("filter")),
            Some(check) => {
                let bound = check.bind(py);
                if let Ok(name) = bound.extract::<String>() {
                    return Ok(Self::leaf(&name));
                }
                if !bound.is_callable() {
                    return Err(PyTypeError::new_err(format!(
                        "Filter takes a sync callable, not {}",
                        bound
                            .get_type()
                            .name()
                            .map(|n| n.to_string())
                            .unwrap_or_default()
                    )));
                }
                let inspect = PyModule::import(py, "inspect")?;
                if inspect
                    .getattr("iscoroutinefunction")?
                    .call1((bound,))?
                    .is_truthy()?
                {
                    return Err(PyTypeError::new_err(
                        "Filter takes a sync callable, not a coroutine function",
                    ));
                }
                Ok(Self {
                    node: FilterNode::Predicate(check),
                })
            }
        }
    }
    fn __and__(&self, py: Python<'_>, other: PyRef<'_, Filter>) -> Filter {
        Filter {
            node: FilterNode::And(
                Box::new(self.node.clone_node(py)),
                Box::new(other.node.clone_node(py)),
            ),
        }
    }
    fn __or__(&self, py: Python<'_>, other: PyRef<'_, Filter>) -> Filter {
        Filter {
            node: FilterNode::Or(
                Box::new(self.node.clone_node(py)),
                Box::new(other.node.clone_node(py)),
            ),
        }
    }
    fn __invert__(&self, py: Python<'_>) -> Filter {
        Filter {
            node: FilterNode::Not(Box::new(self.node.clone_node(py))),
        }
    }
    fn __bool__(&self) -> PyResult<bool> {
        Err(PyTypeError::new_err(
            "a Filter has no truth value; combine filters with &, | and ~",
        ))
    }
    #[pyo3(signature = (message=None))]
    fn __call__(&self, py: Python<'_>, message: Option<Py<PyAny>>) -> PyResult<bool> {
        match message {
            None => Ok(false),
            Some(message) => self.node.eval(py, message.bind(py)),
        }
    }
    fn __repr__(&self) -> String {
        format!("Filter({})", self.node.describe())
    }
}

pub const ETHENE_FILTER_NAMES: &[&str] = &[
    "out", "private", "group", "channel", "text", "media", "photo",
    "video", "audio", "document", "sticker", "forwarded", "reply",
    "mentioned", "via_bot", "command", "editable",
];

#[pyclass(module = "rcub_rust_compat", name = "Filters")]
pub struct Filters;

#[pymethods]
impl Filters {
    #[new]
    fn new() -> Self {
        Self
    }
    #[getter]
    fn Filter(&self, py: Python<'_>) -> Py<PyAny> {
        py.get_type::<Filter>().into_any().unbind()
    }
    #[pyo3(signature = (*ids))]
    fn chat(&self, ids: &Bound<'_, PyTuple>) -> PyResult<Filter> {
        Ok(Filter {
            node: FilterNode::Chat(
                ids.iter()
                    .map(|v| v.extract::<i64>())
                    .collect::<PyResult<Vec<_>>>()?,
            ),
        })
    }
    #[pyo3(signature = (*ids))]
    fn user(&self, ids: &Bound<'_, PyTuple>) -> PyResult<Filter> {
        Ok(Filter {
            node: FilterNode::User(
                ids.iter()
                    .map(|v| v.extract::<i64>())
                    .collect::<PyResult<Vec<_>>>()?,
            ),
        })
    }
    #[pyo3(signature = (pattern, flags=0))]
    fn regex(&self, py: Python<'_>, pattern: String, flags: i64) -> PyResult<Filter> {
        let re = PyModule::import(py, "re")?;
        let compiled = re.getattr("compile")?.call1((pattern, flags))?;
        Ok(Filter {
            node: FilterNode::Regex(compiled.unbind()),
        })
    }
    fn __getattr__(&self, name: &str) -> PyResult<Filter> {
        if ETHENE_FILTER_NAMES.contains(&name) {
            Ok(Filter::leaf(name))
        } else {
            Err(PyAttributeError::new_err(format!(
                "filters has no attribute {name:?}"
            )))
        }
    }
    fn __repr__(&self) -> &'static str {
        "<filters>"
    }
}

#[pyclass(module = "rcub_rust_compat", name = "Grant")]
#[derive(Clone)]
pub struct Grant {
    #[pyo3(get, set)]
    pub who: String,
    #[pyo3(get, set)]
    pub what: String,
    #[pyo3(get, set)]
    pub chat: Option<i64>,
    #[pyo3(get, set)]
    pub until: i64,
}

#[pymethods]
impl Grant {
    #[new]
    #[pyo3(signature = (who, what, chat=None, until=None))]
    fn new(who: String, what: String, chat: Option<i64>, until: Option<i64>) -> Self {
        Self {
            who,
            what,
            chat,
            until: until.unwrap_or(0),
        }
    }
    #[pyo3(signature = (now=None))]
    fn alive(&self, now: Option<i64>) -> bool {
        let now = now.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        });
        self.until == 0 || self.until > now
    }
    #[pyo3(signature = (key, chat=None))]
    fn covers(&self, key: &str, chat: Option<i64>) -> bool {
        let what_ok = self.what == key
            || self
                .what
                .strip_suffix(".*")
                .map(|prefix| key == prefix || key.starts_with(&format!("{prefix}.")))
                .unwrap_or(false);
        if !what_ok {
            return false;
        }
        match (self.chat, chat) {
            (None, _) => true,
            (Some(grant_chat), Some(chat)) => bare_id(grant_chat) == bare_id(chat),
            (Some(_), None) => false,
        }
    }
    fn __eq__(&self, other: PyRef<'_, Grant>) -> bool {
        self.who == other.who
            && self.what == other.what
            && self.chat == other.chat
            && self.until == other.until
    }
    fn __repr__(&self) -> String {
        format!(
            "Grant({:?}, {:?}, chat={:?}, until={})",
            self.who, self.what, self.chat, self.until
        )
    }
}

#[pyclass(module = "rcub_rust_compat", name = "Place")]
#[derive(Clone)]
pub struct Place {
    #[pyo3(get, set)]
    pub id: Option<i64>,
    #[pyo3(get, set)]
    pub kind: String,
}

impl Place {
    pub fn from_message(msg: &Bound<'_, PyAny>) -> Self {
        let chat_id = msg_i64(msg, "chat_id");
        let kind = if msg_bool(msg, "is_private") {
            "pm"
        } else if msg_bool(msg, "is_channel") && !msg_bool(msg, "is_group") {
            "channel"
        } else if msg_bool(msg, "is_group") {
            "group"
        } else {
            match chat_id {
                Some(id) if id > 0 => "pm",
                Some(_) => "group",
                None => "pm",
            }
        };
        Self {
            id: chat_id,
            kind: kind.to_string(),
        }
    }
}

#[pymethods]
impl Place {
    #[new]
    #[pyo3(signature = (id=None, kind=None))]
    fn new(id: Option<i64>, kind: Option<String>) -> Self {
        Self {
            id,
            kind: kind.unwrap_or_else(|| "pm".into()),
        }
    }
    #[staticmethod]
    #[pyo3(name = "from_message")]
    fn from_message_py(message: &Bound<'_, PyAny>) -> Self {
        Self::from_message(message)
    }
    fn __repr__(&self) -> String {
        format!("Place({:?}, {:?})", self.id, self.kind)
    }
}

#[pyclass(module = "rcub_rust_compat", name = "Spec")]
pub struct EtheneSpec {
    #[pyo3(get)]
    pub kind: String,
    #[pyo3(get)]
    pub name: String,
    #[pyo3(get)]
    pub aliases: Vec<String>,
    #[pyo3(get)]
    pub access: Vec<String>,
    #[pyo3(get)]
    pub dangerous: bool,
    pub filter: Option<Py<PyAny>>,
    #[pyo3(get)]
    pub doc: String,
    #[pyo3(get)]
    pub prefix: Option<String>,
    #[pyo3(get)]
    pub event: Option<String>,
    pub updates: Option<Py<PyAny>>,
}

#[pymethods]
impl EtheneSpec {
    #[new]
    #[pyo3(signature = (kind, name, aliases=None, access=None, dangerous=false, filter=None, doc=None, prefix=None, event=None, updates=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        kind: String,
        name: String,
        aliases: Option<Vec<String>>,
        access: Option<Vec<String>>,
        dangerous: bool,
        filter: Option<Py<PyAny>>,
        doc: Option<String>,
        prefix: Option<String>,
        event: Option<String>,
        updates: Option<Py<PyAny>>,
    ) -> Self {
        Self {
            kind,
            name,
            aliases: aliases.unwrap_or_default(),
            access: access.unwrap_or_default(),
            dangerous,
            filter,
            doc: doc.unwrap_or_default(),
            prefix,
            event,
            updates,
        }
    }
    #[getter]
    fn filter(&self, py: Python<'_>) -> Py<PyAny> {
        self.filter
            .as_ref()
            .map(|f| f.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    #[getter]
    fn updates(&self, py: Python<'_>) -> Py<PyAny> {
        self.updates
            .as_ref()
            .map(|f| f.clone_ref(py))
            .unwrap_or_else(|| py.None())
    }
    fn handler_key(&self, module: &str) -> String {
        handler_key(module, self)
    }
    fn __repr__(&self) -> String {
        format!("Spec({:?}, {:?})", self.kind, self.name)
    }
}

pub fn handler_key(module: &str, spec: &EtheneSpec) -> String {
    match spec.kind.as_str() {
        "command" => format!("{module}.{}", spec.name),
        "callback" => format!(
            "{module}.callback.{}",
            spec.prefix.as_deref().unwrap_or(&spec.name)
        ),
        "inline_query" => format!("{module}.inline.{}", spec.name),
        "guest_command" => format!("{module}.guest.{}", spec.name),
        kind => format!("{module}.{kind}.{}", spec.name),
    }
}

const RIGHTS_OWNER: &str = "ataraxia.rights";

fn rights_get(store: &DbStore, key: &str) -> serde_json::Value {
    let value = store
        .lock()
        .unwrap()
        .get(&(RIGHTS_OWNER.to_string(), key.to_string()))
        .map(|value| Python::attach(|py| value.clone_ref(py)));
    match value {
        Some(value) => Python::attach(|py| {
            py_to_json(value.bind(py))
        }),
        None => serde_json::Value::Null,
    }
}
fn rights_set(store: &DbStore, key: &str, value: serde_json::Value) {
    let py_value = Python::attach(|py| {
        json_to_py(py, &value)
    });
    if let Ok(py_value) = py_value {
        store.lock().unwrap().insert(
            (RIGHTS_OWNER.to_string(), key.to_string()),
            py_value,
        );
    }
}
fn json_i64_list(value: &serde_json::Value) -> Vec<i64> {
    value
        .as_array()
        .map(|items| items.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default()
}
fn grant_to_json(grant: &Grant) -> serde_json::Value {
    serde_json::json!({
        "who": grant.who, "what": grant.what,
        "chat": grant.chat, "until": grant.until,
    })
}
fn grant_from_json(value: &serde_json::Value) -> Option<Grant> {
    Some(Grant {
        who: value.get("who")?.as_str()?.to_string(),
        what: value.get("what")?.as_str()?.to_string(),
        chat: value.get("chat").and_then(|v| v.as_i64()),
        until: value.get("until").and_then(|v| v.as_i64()).unwrap_or(0),
    })
}

/// Ethene Guard: owners/groups/grants persisted in the
/// "ataraxia.rights" db section; fail-closed for member/admin
/// roles without perms data.
#[pyclass(module = "rcub_rust_compat", name = "Guard")]
pub struct Guard {
    pub store: DbStore,
    pub owner_id: i64,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            store: ftg_shared_store(),
            owner_id: std::env::var("RCUB_OWNER_ID")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        }
    }
}

impl Guard {
    fn stored_owners(&self) -> Vec<i64> {
        json_i64_list(&rights_get(&self.store, "owners"))
    }
    fn stored_groups(&self) -> serde_json::Map<String, serde_json::Value> {
        rights_get(&self.store, "groups")
            .as_object()
            .cloned()
            .unwrap_or_default()
    }
    fn stored_grants(&self) -> Vec<Grant> {
        rights_get(&self.store, "grants")
            .as_array()
            .map(|items| items.iter().filter_map(grant_from_json).collect())
            .unwrap_or_default()
    }
    fn save_grants(&self, grants: &[Grant]) {
        rights_set(
            &self.store,
            "grants",
            serde_json::Value::Array(grants.iter().map(grant_to_json).collect()),
        );
    }
    pub fn owners_list(&self) -> Vec<i64> {
        let mut owners = Vec::new();
        if self.owner_id != 0 {
            owners.push(self.owner_id);
        }
        for owner in self.stored_owners() {
            if owner != 0 && !owners.contains(&owner) {
                owners.push(owner);
            }
        }
        owners
    }
    fn named_grant(
        &self,
        key: &str,
        user: i64,
        chat: Option<i64>,
    ) -> bool {
        let groups = self.stored_groups();
        let user_groups: Vec<String> = groups
            .iter()
            .filter(|(_, members)| json_i64_list(members).contains(&user))
            .map(|(name, _)| name.clone())
            .collect();
        self.stored_grants().iter().any(|grant| {
            grant.alive(None)
                && grant.covers(key, chat)
                && (grant.who == format!("user:{user}")
                    || grant
                        .who
                        .strip_prefix("group:")
                        .map(|name| user_groups.iter().any(|g| g == name))
                        .unwrap_or(false))
        })
    }
    fn role_grants(&self, key: &str, chat: Option<i64>) -> Vec<String> {
        self.stored_grants()
            .iter()
            .filter(|grant| grant.alive(None) && grant.covers(key, chat))
            .filter_map(|grant| grant.who.strip_prefix("role:").map(str::to_string))
            .collect()
    }
    pub fn allows_sync(
        &self,
        user: Option<i64>,
        module: Option<&str>,
        spec: Option<&EtheneSpec>,
        event: Option<&Bound<'_, PyAny>>,
    ) -> bool {
        let Some(user) = user.filter(|u| *u != 0) else {
            return false;
        };
        if self.owners_list().contains(&user) {
            return true;
        }
        let Some(module) = module else {
            return false;
        };
        let key = match spec {
            Some(spec) => handler_key(module, spec),
            None => module.to_string(),
        };
        let place = event.map(Place::from_message);
        let chat = place.as_ref().and_then(|p| p.id);
        if spec.map(|s| s.dangerous).unwrap_or(false) {
            return self.named_grant(&key, user, chat);
        }
        if self.named_grant(&key, user, chat) {
            return true;
        }
        // Access roles declared on the spec act as role grants.
        let mut roles = self.role_grants(&key, chat);
        if let Some(spec) = spec {
            for role in &spec.access {
                if !roles.contains(role) {
                    roles.push(role.clone());
                }
            }
        }
        if roles.is_empty() {
            return false;
        }
        let place_kind = place.as_ref().map(|p| p.kind.as_str()).unwrap_or("pm");
        for role in &roles {
            match role.as_str() {
                "everyone" => return true,
                "pm" => {
                    if place_kind == "pm"
                        && chat.map(|c| bare_id(c) == bare_id(user)).unwrap_or(false)
                    {
                        return true;
                    }
                    if spec.map(|s| s.kind.as_str()) == Some("inline_query")
                        && chat.is_none()
                    {
                        return true;
                    }
                }
                _ if role == "creator" || role == "member" || role.starts_with("admin") => {
                    if place_kind != "group" {
                        continue;
                    }
                    let Some(event) = event else { continue };
                    let perms = msg_attr(event, "sender_perms")
                        .or_else(|| msg_attr(event, "perms"));
                    let flag = |name: &str| -> bool {
                        if msg_bool(event, name) {
                            return true;
                        }
                        perms
                            .as_ref()
                            .map(|p| msg_bool(p, name))
                            .unwrap_or(false)
                    };
                    if flag("banned") || flag("has_left") {
                        continue;
                    }
                    let is_creator = flag("is_creator") || flag("creator");
                    let is_admin = flag("is_admin") || flag("admin");
                    let is_member = flag("is_member")
                        || flag("member")
                        || perms.is_some();
                    if is_creator {
                        return true;
                    }
                    match role.as_str() {
                        "member" => {
                            if is_member || is_admin {
                                return true;
                            }
                        }
                        "admin" => {
                            if is_admin {
                                return true;
                            }
                        }
                        "creator" => {}
                        other => {
                            if let Some(perm) = other.strip_prefix("admin:") {
                                if is_admin && flag(perm) {
                                    return true;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }
}

#[pymethods]
impl Guard {
    #[new]
    #[pyo3(signature = (owner_id=None, *_args, **_kwargs))]
    fn new(
        owner_id: Option<i64>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        let mut guard = Self::default();
        if let Some(owner_id) = owner_id {
            guard.owner_id = owner_id;
        }
        guard
    }
    #[getter]
    fn owners(&self) -> Vec<i64> {
        self.owners_list()
    }
    #[getter]
    fn groups(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        json_to_py(py, &serde_json::Value::Object(self.stored_groups()))
    }
    #[getter]
    fn grants(&self) -> Vec<Grant> {
        self.stored_grants()
    }
    #[getter]
    fn users(&self) -> Vec<i64> {
        let mut users = self.owners_list();
        for grant in self.stored_grants() {
            if let Some(id) = grant
                .who
                .strip_prefix("user:")
                .and_then(|v| v.parse::<i64>().ok())
            {
                if !users.contains(&id) {
                    users.push(id);
                }
            }
        }
        users
    }
    fn allow(&self, grant: PyRef<'_, Grant>) -> Grant {
        let grant = grant.clone();
        let mut grants = self.stored_grants();
        grants.retain(|g| {
            !(g.who == grant.who && g.what == grant.what && g.chat == grant.chat)
        });
        grants.push(grant.clone());
        self.save_grants(&grants);
        grant
    }
    #[pyo3(signature = (who, what, chat=None))]
    fn deny(&self, who: String, what: String, chat: Option<i64>) -> bool {
        let mut grants = self.stored_grants();
        let before = grants.len();
        grants.retain(|g| !(g.who == who && g.what == what && g.chat == chat));
        let removed = grants.len() != before;
        if removed {
            self.save_grants(&grants);
        }
        removed
    }
    fn add_owner(&self, user_id: i64) -> Vec<i64> {
        let mut owners = self.stored_owners();
        if user_id != 0 && !owners.contains(&user_id) {
            owners.push(user_id);
            rights_set(
                &self.store,
                "owners",
                serde_json::Value::Array(
                    owners.iter().map(|id| serde_json::json!(id)).collect(),
                ),
            );
        }
        self.owners_list()
    }
    fn remove_owner(&self, user_id: i64) -> bool {
        let mut owners = self.stored_owners();
        let before = owners.len();
        owners.retain(|id| *id != user_id);
        let removed = owners.len() != before;
        if removed {
            rights_set(
                &self.store,
                "owners",
                serde_json::Value::Array(
                    owners.iter().map(|id| serde_json::json!(id)).collect(),
                ),
            );
        }
        removed
    }
    #[pyo3(signature = (name, members=None))]
    fn set_group(
        &self,
        py: Python<'_>,
        name: String,
        members: Option<Vec<i64>>,
    ) -> PyResult<Py<PyAny>> {
        let mut groups = self.stored_groups();
        groups.insert(
            name,
            serde_json::Value::Array(
                members
                    .unwrap_or_default()
                    .iter()
                    .map(|id| serde_json::json!(id))
                    .collect(),
            ),
        );
        rights_set(&self.store, "groups", serde_json::Value::Object(groups));
        self.groups(py)
    }
    fn add_to_group(&self, py: Python<'_>, name: String, user_id: i64) -> PyResult<Py<PyAny>> {
        let mut groups = self.stored_groups();
        let mut members = groups
            .get(&name)
            .map(json_i64_list)
            .unwrap_or_default();
        if !members.contains(&user_id) {
            members.push(user_id);
        }
        groups.insert(
            name,
            serde_json::Value::Array(
                members.iter().map(|id| serde_json::json!(id)).collect(),
            ),
        );
        rights_set(&self.store, "groups", serde_json::Value::Object(groups));
        self.groups(py)
    }
    fn remove_from_group(
        &self,
        py: Python<'_>,
        name: String,
        user_id: i64,
    ) -> PyResult<Py<PyAny>> {
        let mut groups = self.stored_groups();
        if let Some(members) = groups.get(&name).map(json_i64_list) {
            let members: Vec<i64> =
                members.into_iter().filter(|id| *id != user_id).collect();
            groups.insert(
                name,
                serde_json::Value::Array(
                    members.iter().map(|id| serde_json::json!(id)).collect(),
                ),
            );
            rights_set(&self.store, "groups", serde_json::Value::Object(groups));
        }
        self.groups(py)
    }
    fn remove_group(&self, name: String) -> bool {
        let mut groups = self.stored_groups();
        let removed = groups.remove(&name).is_some();
        if removed {
            rights_set(&self.store, "groups", serde_json::Value::Object(groups));
        }
        removed
    }
    #[pyo3(signature = (user, module, spec=None))]
    fn personal(
        &self,
        user: i64,
        module: String,
        spec: Option<PyRef<'_, EtheneSpec>>,
    ) -> Grant {
        let key = match spec.as_deref() {
            Some(spec) => handler_key(&module, spec),
            None => format!("{module}.*"),
        };
        let grant = Grant {
            who: format!("user:{user}"),
            what: key,
            chat: None,
            until: 0,
        };
        let mut grants = self.stored_grants();
        grants.retain(|g| {
            !(g.who == grant.who && g.what == grant.what && g.chat == grant.chat)
        });
        grants.push(grant.clone());
        self.save_grants(&grants);
        grant
    }
    #[pyo3(signature = (user=None, module=None, spec=None, event=None))]
    fn allows(
        &self,
        py: Python<'_>,
        user: Option<i64>,
        module: Option<String>,
        spec: Option<PyRef<'_, EtheneSpec>>,
        event: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let result = self.allows_sync(
            user,
            module.as_deref(),
            spec.as_deref(),
            event.as_ref().map(|e| e.bind(py)),
        );
        Ok(AwaitableValue::new(
            py,
            result.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    #[pyo3(signature = (user=None, module=None, spec=None, event=None))]
    fn check(
        &self,
        py: Python<'_>,
        user: Option<i64>,
        module: Option<String>,
        spec: Option<PyRef<'_, EtheneSpec>>,
        event: Option<Py<PyAny>>,
    ) -> bool {
        self.allows_sync(
            user,
            module.as_deref(),
            spec.as_deref(),
            event.as_ref().map(|e| e.bind(py)),
        )
    }
    #[pyo3(name = "_allows_sync", signature = (module=None, spec=None, user=None, event=None))]
    fn allows_sync_py(
        &self,
        py: Python<'_>,
        module: Option<String>,
        spec: Option<PyRef<'_, EtheneSpec>>,
        user: Option<i64>,
        event: Option<Py<PyAny>>,
    ) -> bool {
        self.allows_sync(
            user,
            module.as_deref(),
            spec.as_deref(),
            event.as_ref().map(|e| e.bind(py)),
        )
    }
    #[pyo3(name = "_named_grant", signature = (module, spec, user, event=None))]
    fn named_grant_py(
        &self,
        py: Python<'_>,
        module: String,
        spec: PyRef<'_, EtheneSpec>,
        user: i64,
        event: Option<Py<PyAny>>,
    ) -> bool {
        let chat = event
            .as_ref()
            .and_then(|e| msg_i64(e.bind(py), "chat_id"));
        self.named_grant(&handler_key(&module, &spec), user, chat)
    }
}

// Generic decorator kinds used across frameworks.
macro_rules! kind_decorator {
    ($fn_name:ident, $kind:literal) => {
        #[pyfunction]
        #[pyo3(signature = (*args, **kwargs))]
        fn $fn_name(
            py: Python<'_>,
            args: &Bound<'_, PyTuple>,
            kwargs: Option<&Bound<'_, PyDict>>,
        ) -> PyResult<Py<PyAny>> {
            decorator_impl(py, $kind, args, kwargs)
        }
    };
}
kind_decorator!(inline_handler, "inline_handler");
kind_decorator!(callback_handler, "callback_handler");
kind_decorator!(guest_command, "guest_command");
kind_decorator!(bot_command, "bot_command");
kind_decorator!(raw_handler, "raw_handler");
kind_decorator!(tag_decorator, "tag");
kind_decorator!(on_decorator, "on");
kind_decorator!(debug_method, "debug_method");
kind_decorator!(placeholder_decorator, "placeholder");
kind_decorator!(owner_decorator, "owner");
kind_decorator!(sudo_decorator, "sudo");
kind_decorator!(support_decorator, "support");
kind_decorator!(pm_decorator, "pm");
kind_decorator!(inline_everyone_decorator, "inline_everyone");
kind_decorator!(callback_decorator, "callback");
kind_decorator!(event_decorator, "event");
kind_decorator!(method_decorator, "method");
kind_decorator!(owner_only_decorator, "owner_only");
kind_decorator!(permissions_decorator, "permissions");
kind_decorator!(error_handler_decorator, "error_handler");
kind_decorator!(inline_query_decorator, "inline_query");
kind_decorator!(bot_event_decorator, "bot_event");
kind_decorator!(raw_decorator, "raw");
kind_decorator!(need_update_decorator, "need_update");

// Extra utils.
#[pyfunction]
fn get_args_split_by(py: Python<'_>, message: Py<PyAny>, separator: String) -> Vec<String> {
    get_args_raw(message, py)
        .split(&separator)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
#[pyfunction]
fn escape_quotes(text: String) -> String {
    text.replace('"', "&quot;").replace('\'', "&#x27;")
}
#[pyfunction]
fn remove_html(text: String) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}
#[pyfunction]
#[pyo3(signature = (text, size=4096))]
fn smart_split(text: String, size: usize) -> Vec<String> {
    if size == 0 { return vec![text]; }
    let mut parts = Vec::new();
    let mut rest = text.as_str();
    while rest.len() > size {
        let mut cut = size;
        while !rest.is_char_boundary(cut) { cut -= 1; }
        if let Some(pos) = rest[..cut].rfind('\n') {
            if pos > size / 2 { cut = pos; }
        }
        parts.push(rest[..cut].to_string());
        rest = rest[cut..].trim_start_matches('\n');
    }
    if !rest.is_empty() { parts.push(rest.to_string()); }
    parts
}
#[pyfunction]
fn check_url(url: String) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}
#[pyfunction]
fn get_prefix() -> &'static str { "." }
#[pyfunction]
fn formatted_uptime() -> &'static str { "0s" }
#[pyfunction]
#[pyo3(signature = (*args, **kwargs))]
fn make_cb_button(py: Python<'_>, args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
    let dict = PyDict::new(py);
    if let Ok(text) = args.get_item(0) {
        dict.set_item("text", text)?;
    }
    if let Some(kwargs) = kwargs {
        for (k, v) in kwargs.iter() {
            dict.set_item(k, v)?;
        }
    }
    Ok(dict.into_any().unbind())
}
#[pyfunction]
fn normalize_inline_message_id(value: Py<PyAny>) -> Py<PyAny> { value }
#[pyfunction]
fn account_has_premium() -> bool { false }
#[pyfunction]
fn tg_emoji_to_link(text: String) -> String { text }
#[pyfunction]
fn geek_compat(code: String) -> String {
    // Geek inline compat rewrite (hikka inline_units _hh_geek_compat):
    // `from ..inline import X` -> `from ..inline.types import X`,
    // `rand` -> `from ..utils import rand`, GeekInlineQuery ->
    // InlineQuery, self.inline._bot -> self.inline.bot.
    let mut out = String::new();
    for line in code.lines() {
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        if let Some(rest) = trimmed
            .strip_prefix("from ..inline import ")
            .or_else(|| trimmed.strip_prefix("from..inline import "))
        {
            let names: Vec<&str> = rest
                .trim_matches(|c| c == '(' || c == ')')
                .split(',')
                .map(|n| n.trim())
                .filter(|n| !n.is_empty())
                .collect();
            let mut inline_names = Vec::new();
            for name in names {
                if name == "rand" {
                    out.push_str(&format!("{indent}from ..utils import rand\n"));
                } else {
                    inline_names.push(name.replace("GeekInlineQuery", "InlineQuery"));
                }
            }
            if !inline_names.is_empty() {
                out.push_str(&format!(
                    "{indent}from ..inline.types import {}\n",
                    inline_names.join(", ")
                ));
            }
            continue;
        }
        out.push_str(
            &line
                .replace("GeekInlineQuery", "InlineQuery")
                .replace("self.inline._bot", "self.inline.bot"),
        );
        out.push('\n');
    }
    out
}

/// Telethon Button builder surface.
#[pyclass(module = "rcub_rust_compat")]
pub struct Button;

#[pymethods]
impl Button {
    #[staticmethod]
    #[pyo3(signature = (text, data=None, **_kwargs))]
    fn inline(py: Python<'_>, text: String, data: Option<Py<PyAny>>, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(py);
        dict.set_item("text", text)?;
        if let Some(data) = data { dict.set_item("data", data)?; }
        Ok(dict.into_any().unbind())
    }
    #[staticmethod]
    #[pyo3(signature = (text, url=None, **_kwargs))]
    fn url(py: Python<'_>, text: String, url: Option<String>, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(py);
        dict.set_item("text", text)?;
        if let Some(url) = url { dict.set_item("url", url)?; }
        Ok(dict.into_any().unbind())
    }
    #[staticmethod]
    #[pyo3(signature = (text, **_kwargs))]
    fn text(py: Python<'_>, text: String, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(py);
        dict.set_item("text", text)?;
        Ok(dict.into_any().unbind())
    }
}

#[pyclass(module = "rcub_rust_compat", subclass)]
#[derive(Clone, Default)]
pub struct TelethonMessage {
    pub raw_text: String,
}

#[pymethods]
impl TelethonMessage {
    #[new]
    #[pyo3(signature = (text=None))]
    fn new(text: Option<String>) -> Self { Self { raw_text: text.unwrap_or_default() } }
    #[getter]
    fn text(&self) -> String { self.raw_text.clone() }
}

// ---------------------------------------------------------------------------
// Deep parity: telethon TL registry, inline units, pointers middleware,
// Ethene Guard/.atx, FTG database frontend, surface/tree import leaks.
//
// The TL constructor data is the same generated registry the Python
// sidecar ships (src/compats/telethon/tl_*.py, layer 233); it is
// embedded at compile time and parsed/registered here in Rust, so
// no Python compat code runs. Classes are created lazily per
// constructor (one canonical class across telethon/herokutl/
// hikkatl/ataraxiatl and types/tl.types) as subclasses of the Rust
// TLObject/TLRequest bases below.
// ---------------------------------------------------------------------------

const TL_REGISTRY_TYPES: &str = include_str!("compats/telethon/tl_types.py");
const TL_REGISTRY_NAMESPACED: &str =
    include_str!("compats/telethon/tl_namespaced.py");
const TL_REGISTRY_FUNCTIONS: &str =
    include_str!("compats/telethon/tl_functions.py");

#[derive(Clone)]
struct TlEntry {
    constructor_id: u32,
    fields: Vec<String>,
}

#[derive(Default)]
struct TlRegistryData {
    types: HashMap<String, TlEntry>,
    functions: HashMap<(String, String), TlEntry>,
    namespaced: HashMap<(String, String), TlEntry>,
    function_namespaces: Vec<String>,
    type_namespaces: Vec<String>,
}

fn parse_tl_registry() -> TlRegistryData {
    let mut data = TlRegistryData::default();
    let mut fn_ns: HashSet<String> = HashSet::new();
    let mut ty_ns: HashSet<String> = HashSet::new();
    for source in [TL_REGISTRY_TYPES, TL_REGISTRY_NAMESPACED, TL_REGISTRY_FUNCTIONS] {
        for line in source.lines() {
            let parts: Vec<&str> = line.split(' ').collect();
            if parts.len() < 3 {
                continue;
            }
            let fields = |raw: Option<&&str>| -> Vec<String> {
                raw.filter(|s| !s.is_empty())
                    .map(|s| s.split(',').map(|f| f.to_string()).collect())
                    .unwrap_or_default()
            };
            match parts[0] {
                "T" if parts.len() >= 3 => {
                    if let Ok(cid) = u32::from_str_radix(parts[2], 16) {
                        data.types.insert(
                            parts[1].to_string(),
                            TlEntry { constructor_id: cid, fields: fields(parts.get(3)) },
                        );
                    }
                }
                "F" | "N" if parts.len() >= 4 => {
                    if let Ok(cid) = u32::from_str_radix(parts[3], 16) {
                        let entry = TlEntry {
                            constructor_id: cid,
                            fields: fields(parts.get(4)),
                        };
                        if parts[0] == "F" {
                            if parts[1] != "-" {
                                fn_ns.insert(parts[1].to_string());
                            }
                            data.functions
                                .insert((parts[1].into(), parts[2].into()), entry);
                        } else {
                            ty_ns.insert(parts[1].to_string());
                            data.namespaced
                                .insert((parts[1].into(), parts[2].into()), entry);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    data.function_namespaces = fn_ns.into_iter().collect();
    data.function_namespaces.sort();
    data.type_namespaces = ty_ns.into_iter().collect();
    data.type_namespaces.sort();
    data
}

/// Shared lazy-class cache: TL types/functions/namespaced types and
/// generic stub classes, canonical across every alias top.
#[derive(Default)]
struct ClassCache {
    tl_request: Option<Py<PyAny>>,
    types: HashMap<String, Py<PyAny>>,
    functions: HashMap<(String, String), Py<PyAny>>,
    namespaced: HashMap<(String, String), Py<PyAny>>,
    generic: HashMap<(String, String), Py<PyAny>>,
    subclasses: HashMap<String, Py<PyAny>>,
}

struct DeepState {
    registry: TlRegistryData,
    cache: Mutex<ClassCache>,
}

type SharedDeep = Arc<DeepState>;

fn make_subclass(
    py: Python<'_>,
    name: &str,
    base: &Bound<'_, PyAny>,
    module: &str,
    attrs: &[(&str, Py<PyAny>)],
) -> PyResult<Py<PyAny>> {
    let dict = PyDict::new(py);
    dict.set_item("__module__", module)?;
    for (key, value) in attrs {
        dict.set_item(key, value.clone_ref(py))?;
    }
    let bases = PyTuple::new(py, [base.clone()])?;
    let cls = py
        .get_type::<PyType>()
        .call1((name, bases, dict))?;
    Ok(cls.unbind())
}

fn cached_subclass(
    state: &SharedDeep,
    py: Python<'_>,
    key: &str,
    name: &str,
    base: &Bound<'_, PyAny>,
    module: &str,
    attrs: &[(&str, Py<PyAny>)],
) -> PyResult<Py<PyAny>> {
    if let Some(cls) = state.cache.lock().unwrap().subclasses.get(key) {
        return Ok(cls.clone_ref(py));
    }
    let cls = make_subclass(py, name, base, module, attrs)?;
    state
        .cache
        .lock()
        .unwrap()
        .subclasses
        .insert(key.to_string(), cls.clone_ref(py));
    Ok(cls)
}

/// telethon.tl.tlobject.TLObject: base of every registry class.
/// Field values live in a Rust-held dict; positional args map to
/// `_fields` in Telethon __init__ order, missing fields are None,
/// unknown attributes are honest AttributeErrors (generic stubs
/// excepted, like the sidecar). Binary serialization is kernel
/// work: __bytes__ raises instead of faking a payload.
#[pyclass(module = "telethon.tl.tlobject", subclass, name = "TLObject")]
pub struct TlObject {
    values: Py<PyDict>,
}

impl TlObject {
    fn fields_of(slf: &Bound<'_, Self>) -> Vec<String> {
        slf.get_type()
            .getattr("_fields")
            .and_then(|f| f.extract::<Vec<String>>())
            .unwrap_or_default()
    }
    fn is_generic(slf: &Bound<'_, Self>) -> bool {
        slf.get_type()
            .getattr("_generic_stub")
            .and_then(|v| v.extract::<bool>())
            .unwrap_or(false)
    }
    fn tl_name(slf: &Bound<'_, Self>) -> String {
        slf.get_type()
            .getattr("_tl_name")
            .and_then(|v| v.extract::<String>())
            .unwrap_or_else(|_| {
                slf.get_type()
                    .getattr("__name__")
                    .and_then(|v| v.extract::<String>())
                    .unwrap_or_else(|_| "TLObject".into())
            })
    }
    fn present_values<'py>(
        slf: &Bound<'py, Self>,
    ) -> PyResult<Vec<(String, Bound<'py, PyAny>)>> {
        let py = slf.py();
        let values = slf.borrow().values.clone_ref(py);
        let values = values.bind(py);
        let mut out = Vec::new();
        for field in Self::fields_of(slf) {
            if let Ok(Some(v)) = values.get_item(&field) {
                if !v.is_none() {
                    out.push((field, v));
                }
            }
        }
        Ok(out)
    }
}

#[pymethods]
impl TlObject {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self { values: PyDict::new(py).unbind() }
    }

    #[pyo3(signature = (*args, **kwargs))]
    fn __init__(
        slf: Bound<'_, Self>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let py = slf.py();
        let fields = Self::fields_of(&slf);
        let values = slf.borrow().values.clone_ref(py);
        let values = values.bind(py);
        for (index, field) in fields.iter().enumerate() {
            let value = match kwargs.and_then(|k| k.get_item(field).ok().flatten()) {
                Some(v) => v,
                None => match args.get_item(index) {
                    Ok(v) => v,
                    Err(_) => py.None().bind(py).clone(),
                },
            };
            values.set_item(field, value)?;
        }
        if let Some(kwargs) = kwargs {
            for (key, value) in kwargs.iter() {
                if values.get_item(&key)?.is_none() {
                    values.set_item(key, value)?;
                }
            }
        }
        // _args/_kwargs like the sidecar stub (modules read them).
        values.set_item("_args", args)?;
        values.set_item(
            "_kwargs",
            kwargs.map(|k| k.clone().into_any()).unwrap_or_else(|| {
                PyDict::new(py).into_any()
            }),
        )?;
        Ok(())
    }

    fn __getattr__(
        slf: Bound<'_, Self>,
        name: &str,
    ) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let values = slf.borrow().values.clone_ref(py);
        if let Ok(Some(v)) = values.bind(py).get_item(name) {
            return Ok(v.unbind());
        }
        if !name.starts_with('_') && Self::is_generic(&slf) {
            // Generic placeholder: nested attribute is another
            // generic stub instance (sidecar _Stub semantics).
            let cls = slf.get_type().into_any().unbind();
            return Ok(cls.bind(py).call0()?.unbind());
        }
        Err(PyAttributeError::new_err(format!(
            "{} object has no attribute {name:?}",
            Self::tl_name(&slf)
        )))
    }

    fn __setattr__(&self, py: Python<'_>, name: &str, value: Py<PyAny>) -> PyResult<()> {
        self.values.bind(py).set_item(name, value)
    }

    fn __delattr__(&self, py: Python<'_>, name: &str) -> PyResult<()> {
        self.values.bind(py).del_item(name)
    }

    #[getter]
    fn __dict__(&self, py: Python<'_>) -> Py<PyDict> {
        self.values.clone_ref(py)
    }

    fn to_dict(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        fn conv(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
            if let Ok(obj) = value.cast::<TlObject>() {
                return TlObject::to_dict(obj.clone());
            }
            if let Ok(list) = value.cast::<PyList>() {
                let out = PyList::empty(py);
                for item in list.iter() {
                    out.append(conv(py, &item)?)?;
                }
                return Ok(out.into_any().unbind());
            }
            if let Ok(tuple) = value.cast::<PyTuple>() {
                let out = PyList::empty(py);
                for item in tuple.iter() {
                    out.append(conv(py, &item)?)?;
                }
                return Ok(out.into_any().unbind());
            }
            Ok(value.clone().unbind())
        }
        let out = PyDict::new(py);
        out.set_item("_", Self::tl_name(&slf))?;
        for (field, value) in Self::present_values(&slf)? {
            out.set_item(field, conv(py, &value)?)?;
        }
        Ok(out.into_any().unbind())
    }

    #[pyo3(signature = (indent=None))]
    fn stringify(slf: Bound<'_, Self>, indent: Option<usize>) -> PyResult<String> {
        let name = Self::tl_name(&slf);
        let mut items = Vec::new();
        for (field, value) in Self::present_values(&slf)? {
            items.push(format!("{field}={}", value.repr()?));
        }
        Ok(match indent {
            None => format!("{name}({})", items.join(", ")),
            Some(pad) => {
                let pad = " ".repeat(pad);
                let mut lines = vec![format!("{name}(")];
                lines.extend(items.iter().map(|i| format!("{pad}{i},")));
                lines.push(")".into());
                lines.join("\n")
            }
        })
    }

    fn __repr__(slf: Bound<'_, Self>) -> PyResult<String> {
        Self::stringify(slf, None)
    }

    fn __str__(slf: Bound<'_, Self>) -> PyResult<String> {
        let py = slf.py();
        let values = slf.borrow().values.clone_ref(py);
        if let Ok(Some(text)) = values.bind(py).get_item("text") {
            if let Ok(text) = text.extract::<String>() {
                if !text.is_empty() {
                    return Ok(text);
                }
            }
        }
        Self::stringify(slf, None)
    }

    fn __eq__(slf: Bound<'_, Self>, other: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        if !slf.get_type().is(&other.get_type()) {
            return Ok(py
                .import("builtins")?
                .getattr("NotImplemented")?
                .unbind());
        }
        let fields = Self::fields_of(&slf);
        let cid: u32 = slf
            .get_type()
            .getattr("CONSTRUCTOR_ID")
            .and_then(|v| v.extract())
            .unwrap_or(0);
        if fields.is_empty() && cid == 0 {
            return Ok((slf.as_ptr() == other.as_ptr())
                .into_pyobject(py)?
                .to_owned()
                .into_any()
                .unbind());
        }
        let mine = Self::present_values(&slf)?;
        let theirs = match other.cast::<TlObject>() {
            Ok(o) => Self::present_values(o)?,
            Err(_) => Vec::new(),
        };
        let mut equal = mine.len() == theirs.len();
        if equal {
            for ((f1, v1), (f2, v2)) in mine.iter().zip(theirs.iter()) {
                if f1 != f2 || !v1.eq(v2)? {
                    equal = false;
                    break;
                }
            }
        }
        Ok(equal.into_pyobject(py)?.to_owned().into_any().unbind())
    }

    fn __hash__(slf: Bound<'_, Self>) -> PyResult<isize> {
        let fields = Self::fields_of(&slf);
        let cid: u32 = slf
            .get_type()
            .getattr("CONSTRUCTOR_ID")
            .and_then(|v| v.extract())
            .unwrap_or(0);
        if fields.is_empty() && cid == 0 {
            return Ok(slf.as_ptr() as isize);
        }
        // Hash of (name, sorted present items); unhashable values
        // fall back to identity, like the sidecar.
        let py = slf.py();
        let items = PyList::empty(py);
        for (field, value) in Self::present_values(&slf)? {
            items.append((field, value))?;
        }
        let key = (Self::tl_name(&slf), items);
        match key.into_pyobject(py).and_then(|k| k.hash()) {
            Ok(h) => Ok(h),
            Err(_) => Ok(slf.as_ptr() as isize),
        }
    }

    fn __bytes__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        // Generic TL serialization: constructor id + present
        // fields in registry order, types inferred from values
        // (bool/int32/int64/double/string/bytes/vector/nested).
        // Exact for unflagged constructors (most requests);
        // flagged types serialize present fields without the
        // flags word, which the kernel raw path does not rely on.
        let py = slf.py();
        let cid: u32 = slf
            .get_type()
            .getattr("CONSTRUCTOR_ID")
            .and_then(|v| v.extract())
            .unwrap_or(0);
        let mut out = Vec::new();
        out.extend_from_slice(&cid.to_le_bytes());
        for (_field, value) in Self::present_values(&slf)? {
            tl_write_value(py, &value, &mut out)?;
        }
        Ok(PyBytes::new(py, &out).into_any().unbind())
    }

    fn _bytes(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        Self::__bytes__(slf)
    }

    fn __bool__(&self) -> bool {
        true
    }
}

fn tl_write_value(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    out: &mut Vec<u8>,
) -> PyResult<()> {
    if value.is_none() {
        return Ok(());
    }
    if let Ok(v) = value.extract::<bool>() {
        let cid: u32 = if v { 0x997275b5 } else { 0xbc799737 };
        out.extend_from_slice(&cid.to_le_bytes());
        return Ok(());
    }
    if let Ok(v) = value.extract::<i64>() {
        if i32::try_from(v).is_ok() {
            out.extend_from_slice(&(v as i32).to_le_bytes());
        } else {
            out.extend_from_slice(&v.to_le_bytes());
        }
        return Ok(());
    }
    if let Ok(v) = value.extract::<f64>() {
        out.extend_from_slice(&v.to_le_bytes());
        return Ok(());
    }
    let bytes: Option<Vec<u8>> =
        if let Ok(text) = value.extract::<String>() {
            Some(text.into_bytes())
        } else {
            value.extract::<Vec<u8>>().ok()
        };
    if let Some(bytes) = bytes {
        // TL bytes/string: 1-byte len (<254) or 254+3-byte len,
        // payload, zero padding to 4-byte alignment.
        let start = out.len();
        if bytes.len() < 254 {
            out.push(bytes.len() as u8);
        } else {
            out.push(254);
            out.extend_from_slice(
                &(bytes.len() as u32).to_le_bytes()[..3],
            );
        }
        out.extend_from_slice(&bytes);
        while (out.len() - start) % 4 != 0 {
            out.push(0);
        }
        return Ok(());
    }
    if let Ok(list) = value.cast::<PyList>() {
        out.extend_from_slice(&0x1cb5c415u32.to_le_bytes());
        out.extend_from_slice(&(list.len() as i32).to_le_bytes());
        for item in list.iter() {
            tl_write_value(py, &item, out)?;
        }
        return Ok(());
    }
    if let Ok(tuple) = value.cast::<PyTuple>() {
        out.extend_from_slice(&0x1cb5c415u32.to_le_bytes());
        out.extend_from_slice(&(tuple.len() as i32).to_le_bytes());
        for item in tuple.iter() {
            tl_write_value(py, &item, out)?;
        }
        return Ok(());
    }
    // Nested TL object.
    let raw = value.call_method0("__bytes__")?;
    if let Ok(bytes) = raw.extract::<Vec<u8>>() {
        out.extend_from_slice(&bytes);
        return Ok(());
    }
    Err(PyTypeError::new_err(format!(
        "cannot TL-serialize {}",
        value.get_type()
    )))
}

impl DeepState {
    fn tl_request(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        if let Some(cls) = &self.cache.lock().unwrap().tl_request {
            return Ok(cls.clone_ref(py));
        }
        let base = py.get_type::<TlObject>().into_any();
        let cls = make_subclass(py, "TLRequest", &base, "telethon.tl.tlobject", &[])?;
        self.cache.lock().unwrap().tl_request = Some(cls.clone_ref(py));
        Ok(cls)
    }

    fn tl_class(
        &self,
        py: Python<'_>,
        name: &str,
        module: &str,
        entry: Option<&TlEntry>,
        request: bool,
    ) -> PyResult<Py<PyAny>> {
        let base = if request {
            self.tl_request(py)?
        } else {
            py.get_type::<TlObject>().into_any().unbind()
        };
        let (cid, fields) = match entry {
            Some(e) => (e.constructor_id, e.fields.clone()),
            None => (0, Vec::new()),
        };
        let fields_tuple = PyTuple::new(py, fields.iter())?;
        make_subclass(
            py,
            name,
            base.bind(py),
            module,
            &[
                ("CONSTRUCTOR_ID", cid.into_pyobject(py)?.to_owned().into_any().unbind()),
                ("SUBCLASS_OF_ID", 0u32.into_pyobject(py)?.to_owned().into_any().unbind()),
                ("_fields", fields_tuple.into_any().unbind()),
                ("_generic_stub", false.into_pyobject(py)?.to_owned().into_any().unbind()),
                ("_tl_name", name.into_pyobject(py)?.to_owned().into_any().unbind()),
            ],
        )
    }

    fn type_class(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        if let Some(cls) = self.cache.lock().unwrap().types.get(name) {
            return Ok(cls.clone_ref(py));
        }
        let entry = self.registry.types.get(name);
        let cls = self.tl_class(py, name, "telethon.tl.types", entry, false)?;
        self.cache
            .lock()
            .unwrap()
            .types
            .insert(name.to_string(), cls.clone_ref(py));
        Ok(cls)
    }

    fn function_class(
        &self,
        py: Python<'_>,
        namespace: &str,
        name: &str,
    ) -> PyResult<Py<PyAny>> {
        let key = (namespace.to_string(), name.to_string());
        if let Some(cls) = self.cache.lock().unwrap().functions.get(&key) {
            return Ok(cls.clone_ref(py));
        }
        let entry = self.registry.functions.get(&key);
        let module = if namespace == "-" {
            "telethon.tl.functions".to_string()
        } else {
            format!("telethon.tl.functions.{namespace}")
        };
        let cls = self.tl_class(py, name, &module, entry, true)?;
        self.cache
            .lock()
            .unwrap()
            .functions
            .insert(key, cls.clone_ref(py));
        Ok(cls)
    }

    fn namespaced_class(
        &self,
        py: Python<'_>,
        namespace: &str,
        name: &str,
    ) -> PyResult<Py<PyAny>> {
        let key = (namespace.to_string(), name.to_string());
        if let Some(cls) = self.cache.lock().unwrap().namespaced.get(&key) {
            return Ok(cls.clone_ref(py));
        }
        let entry = self.registry.namespaced.get(&key);
        let cls = self.tl_class(
            py,
            name,
            &format!("telethon.tl.types.{namespace}"),
            entry,
            false,
        )?;
        self.cache
            .lock()
            .unwrap()
            .namespaced
            .insert(key, cls.clone_ref(py));
        Ok(cls)
    }

    fn generic_class(
        &self,
        py: Python<'_>,
        module: &str,
        name: &str,
    ) -> PyResult<Py<PyAny>> {
        // Canonical per (telethon-family rest, name) so identity
        // holds across alias tops, like the sidecar _stub_class.
        let mut rest = module.to_string();
        for top in ["telethon", "herokutl", "hikkatl", "ataraxiatl"] {
            if module == top || module.starts_with(&format!("{top}.")) {
                rest = format!("telethon{}", &module[top.len()..]);
                break;
            }
        }
        let key = (rest.clone(), name.to_string());
        if let Some(cls) = self.cache.lock().unwrap().generic.get(&key) {
            return Ok(cls.clone_ref(py));
        }
        let base = py.get_type::<TlObject>().into_any();
        let cls = make_subclass(
            py,
            name,
            &base,
            &rest,
            &[
                ("CONSTRUCTOR_ID", 0u32.into_pyobject(py)?.to_owned().into_any().unbind()),
                ("_fields", PyTuple::empty(py).into_any().unbind()),
                ("_generic_stub", true.into_pyobject(py)?.to_owned().into_any().unbind()),
            ],
        )?;
        self.cache
            .lock()
            .unwrap()
            .generic
            .insert(key, cls.clone_ref(py));
        Ok(cls)
    }
}

/// Module-level __getattr__/__dir__ (PEP 562) with Rust behaviour:
/// TL registry resolution, generic stub invention, or honest
/// ImportError for known-but-unimplemented surfaces.
#[pyclass(module = "rcub_rust_compat")]
pub struct ModuleGetAttr {
    state: SharedDeep,
    kind: String,
    module: String,
    namespace: String,
}

#[pymethods]
impl ModuleGetAttr {
    fn __call__(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        if name.starts_with('_') {
            return Err(PyAttributeError::new_err(name.to_string()));
        }
        let cls = match self.kind.as_str() {
            "tl_types" => {
                if !self.state.registry.types.contains_key(name) {
                    return Err(PyAttributeError::new_err(format!(
                        "module {:?} has no attribute {name:?}",
                        self.module
                    )));
                }
                self.state.type_class(py, name)?
            }
            "tl_functions" => {
                // Namespace attribute -> submodule object.
                let sys = PyModule::import(py, "sys")?;
                let modules = sys.getattr("modules")?.cast_into::<PyDict>()?;
                let full = format!("{}.{}", self.module, name);
                if let Ok(Some(module)) = modules.get_item(&full) {
                    return Ok(module.unbind());
                }
                if self.state.registry.function_namespaces.iter().any(|n| n == name) {
                    let module = make_module(py, &full)?;
                    module.setattr("__path__", PyList::empty(py))?;
                    attach_getattr(
                        py,
                        &module,
                        &self.state,
                        "tl_function_ns",
                        &full,
                        name,
                    )?;
                    modules.set_item(&full, &module)?;
                    return Ok(module.into_any().unbind());
                }
                self.state.function_class(py, "-", name)?
            }
            "tl_function_ns" => {
                if !self
                    .state
                    .registry
                    .functions
                    .contains_key(&(self.namespace.clone(), name.to_string()))
                {
                    return Err(PyAttributeError::new_err(format!(
                        "module {:?} has no attribute {name:?}",
                        self.module
                    )));
                }
                self.state.function_class(py, &self.namespace, name)?
            }
            "tl_types_ns" => {
                if !self
                    .state
                    .registry
                    .namespaced
                    .contains_key(&(self.namespace.clone(), name.to_string()))
                {
                    return Err(PyAttributeError::new_err(format!(
                        "module {:?} has no attribute {name:?}",
                        self.module
                    )));
                }
                self.state.namespaced_class(py, &self.namespace, name)?
            }
            "honest" => {
                return Err(PyImportError::new_err(format!(
                    "{}.{name} is not implemented in RCUB compat \
                     (no stub fallback)",
                    self.module
                )));
            }
            "errors" => rpc_error_class(&self.state, py, name)?,
            _ => self.state.generic_class(py, &self.module, name)?,
        };
        // Cache on the module so identity/dir stay stable.
        let sys = PyModule::import(py, "sys")?;
        if let Ok(modules) = sys.getattr("modules")?.cast_into::<PyDict>() {
            if let Ok(Some(module)) = modules.get_item(&self.module) {
                let _ = module.setattr(name, cls.clone_ref(py));
            }
        }
        Ok(cls)
    }
}

#[pyclass(module = "rcub_rust_compat")]
pub struct ModuleDir {
    state: SharedDeep,
    kind: String,
    namespace: String,
    extra: Vec<String>,
}

#[pymethods]
impl ModuleDir {
    fn __call__(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut names: Vec<String> = self.extra.clone();
        match self.kind.as_str() {
            "tl_types" => names.extend(self.state.registry.types.keys().cloned()),
            "tl_function_ns" => names.extend(
                self.state
                    .registry
                    .functions
                    .keys()
                    .filter(|(ns, _)| ns == &self.namespace)
                    .map(|(_, n)| n.clone()),
            ),
            "tl_types_ns" => names.extend(
                self.state
                    .registry
                    .namespaced
                    .keys()
                    .filter(|(ns, _)| ns == &self.namespace)
                    .map(|(_, n)| n.clone()),
            ),
            "tl_functions" => {
                names.extend(self.state.registry.function_namespaces.clone());
                names.extend(
                    self.state
                        .registry
                        .functions
                        .keys()
                        .filter(|(ns, _)| ns == "-")
                        .map(|(_, n)| n.clone()),
                );
            }
            _ => {}
        }
        names.sort();
        names.dedup();
        Ok(PyList::new(py, names)?.into_any().unbind())
    }
}

fn attach_getattr(
    py: Python<'_>,
    module: &Bound<'_, PyModule>,
    state: &SharedDeep,
    kind: &str,
    module_name: &str,
    namespace: &str,
) -> PyResult<()> {
    let getter = Py::new(
        py,
        ModuleGetAttr {
            state: state.clone(),
            kind: kind.to_string(),
            module: module_name.to_string(),
            namespace: namespace.to_string(),
        },
    )?;
    module.setattr("__getattr__", getter)?;
    let dir = Py::new(
        py,
        ModuleDir {
            state: state.clone(),
            kind: kind.to_string(),
            namespace: namespace.to_string(),
            extra: Vec::new(),
        },
    )?;
    module.setattr("__dir__", dir)?;
    Ok(())
}

/// telethon.tl.alltlobjects: lazy name -> TL class mapping.
#[pyclass(module = "rcub_rust_compat")]
pub struct AllTlObjects {
    state: SharedDeep,
}

#[pymethods]
impl AllTlObjects {
    fn __getitem__(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        if self.state.registry.types.contains_key(name) {
            self.state.type_class(py, name)
        } else {
            Err(PyKeyError::new_err(name.to_string()))
        }
    }
    fn __contains__(&self, name: &str) -> bool {
        self.state.registry.types.contains_key(name)
    }
    fn __len__(&self) -> usize {
        self.state.registry.types.len()
    }
    fn keys(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut names: Vec<&String> = self.state.registry.types.keys().collect();
        names.sort();
        Ok(PyList::new(py, names)?.into_any().unbind())
    }
    #[pyo3(signature = (name, default=None))]
    fn get(
        &self,
        py: Python<'_>,
        name: &str,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        if self.state.registry.types.contains_key(name) {
            self.state.type_class(py, name)
        } else {
            Ok(default.unwrap_or_else(|| py.None()))
        }
    }
}

/// Meta-path finder for fake-package submodule imports
/// (`from telethon.tl.functions.account import ...`,
/// `from heroku.inline.types import ...`). Known ataraxia /
/// rcub_modules / friendly_telegram trees are honest: unknown
/// submodules there are ImportErrors, not invented stubs.
#[pyclass(module = "rcub_rust_compat")]
pub struct StubFinder {
    state: SharedDeep,
}

const ATARAXIA_KNOWN: &[&str] = &[
    "loader", "utils", "security", "validators", "types", "inline",
    "geek", "translations", "main", "version", "libraries", "database",
    "log", "pointers", "client", "dispatcher", "inline.bot",
    "inline.botapi", "inline.convert", "inline.errors", "inline.events",
    "inline.form", "inline.guest", "inline.list", "inline.utils",
    "inline.core", "inline.screens", "inline.types", "inline.manager",
    "utils.args", "utils.ataraxia", "utils.entity", "utils.git",
    "utils.messages", "utils.network", "utils.other", "utils.output",
    "utils.placeholders", "utils.platform", "inline.token_obtainment",
    "_internal", "_cache", "_reference_finder", "api", "emoji", "pack",
    "runtime", "runtime.specs", "runtime.filters", "runtime.config",
    "runtime.module", "runtime.guard", "runtime.context",
    "runtime.source", "rights", "forums", "key", "png", "ethene",
    "api.validators", "api.utils",
];
const RCUB_KNOWN: &[&str] = &[
    "loader", "utils", "security", "validators", "types", "inline",
    "database", "translations", "main", "version", "geek", "libraries",
    "pointers", "log", "tl_cache", "dispatcher", "client", "strings",
    "compat", "compat.geek", "compat.dragon", "compat.pyroproxy",
    "web", "web.core", "web.debugger", "_internal", "_local_storage",
    "inline.types", "inline.core", "inline.form", "inline.gallery",
    "inline.list", "inline.events", "inline.utils",
    "inline.query_gallery", "inline.bot_pm", "inline.screens",
    "inline.manager", "inline.guest", "inline.bot", "inline.botapi",
    "inline.convert", "inline.errors", "inline.token_obtainment",
    "utils.args", "utils.ataraxia", "utils.entity", "utils.git",
    "utils.messages", "utils.network", "utils.other", "utils.output",
    "utils.placeholders", "utils.platform", "utils.rich",
    "_reference_finder", "loaded", "_cache", "database.frontend",
    "database.backend", "database.local_backend", "translations.core",
    "configurator", "heroku", "compat.dbhelper", "compat.util",
    "compat.uniborg", "compat.raphielgang",
];
const FTG_KNOWN: &[&str] = &[
    "loader", "utils", "security", "validators", "types", "inline",
    "inline.types", "inline.utils", "inline.core", "inline.form",
    "inline.gallery", "inline.list", "inline.query_gallery",
    "inline.events", "inline.bot_pm", "inline.token_obtainment",
    "strings", "database", "database.frontend", "database.backend",
    "database.local_backend", "translations", "translations.core",
    "main", "version", "configurator", "heroku", "modules",
    "libraries", "log", "compat", "compat.dbhelper", "compat.util",
    "compat.uniborg", "compat.raphielgang", "allmodules",
];

#[pymethods]
impl StubFinder {
    #[pyo3(signature = (fullname, path=None, target=None))]
    fn find_spec(
        &self,
        py: Python<'_>,
        fullname: &str,
        path: Option<Py<PyAny>>,
        target: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let _ = (path, target);
        let sys = PyModule::import(py, "sys")?;
        if sys.getattr("modules")?.contains(fullname)? {
            return Ok(py.None());
        }
        let known = if let Some(rest) = fullname.strip_prefix("rcub_modules.") {
            RCUB_KNOWN.contains(&rest)
        } else if let Some(rest) = fullname.strip_prefix("ataraxia.") {
            ATARAXIA_KNOWN.contains(&rest)
        } else if let Some(rest) = fullname.strip_prefix("friendly_telegram.") {
            FTG_KNOWN.contains(&rest) || rest.starts_with("libraries.")
        } else if let Some(rest) = fullname.strip_prefix("friendly-telegram.") {
            FTG_KNOWN.contains(&rest) || rest.starts_with("libraries.")
        } else {
            [
                "telethon.", "herokutl.", "hikkatl.", "ataraxiatl.",
                "hikka.", "heroku.", "ftg.",
            ]
            .iter()
            .any(|p| fullname.starts_with(p))
        };
        if !known {
            return Ok(py.None());
        }
        let loader = Py::new(py, StubLoader { state: self.state.clone() })?;
        let util = PyModule::import(py, "importlib.util")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("is_package", true)?;
        let spec = util.call_method(
            "spec_from_loader",
            (fullname, loader),
            Some(&kwargs),
        )?;
        Ok(spec.unbind())
    }
}

#[pyclass(module = "rcub_rust_compat")]
pub struct StubLoader {
    state: SharedDeep,
}

#[pymethods]
impl StubLoader {
    fn create_module(
        &self,
        py: Python<'_>,
        spec: Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let name: String = spec.getattr("name")?.extract()?;
        let module = make_module(py, &name)?;
        module.setattr("__path__", PyList::empty(py))?;
        module.setattr("__file__", format!("<rcub_rust_compat stub {name}>"))?;
        // TL-shaped rests resolve through the registry; fixed
        // telethon surfaces stay honest; the rest invent generic
        // stub classes like the sidecar _StubModule.
        let (kind, namespace) = tl_module_kind(&name);
        attach_getattr(py, &module, &self.state, kind, &name, &namespace)?;
        Ok(module.into_any().unbind())
    }
    fn exec_module(&self, _module: Bound<'_, PyAny>) {}
}

fn tl_module_kind(name: &str) -> (&'static str, String) {
    for top in ["telethon", "herokutl", "hikkatl", "ataraxiatl"] {
        if let Some(rest) = name.strip_prefix(&format!("{top}.")) {
            return match rest {
                "tl.types" | "types" => ("tl_types", String::new()),
                "tl.functions" => ("tl_functions", String::new()),
                "errors" | "errors.rpcerrorlist" => ("errors", String::new()),
                _ if rest.starts_with("tl.functions.") => (
                    "tl_function_ns",
                    rest["tl.functions.".len()..].to_string(),
                ),
                _ if rest.starts_with("tl.types.") => (
                    "tl_types_ns",
                    rest["tl.types.".len()..].to_string(),
                ),
                "" | "tl" | "tl.custom" | "custom" | "utils" | "sessions"
                | "hints" | "events" | "extensions" | "extensions.html"
                | "extensions.markdown" | "extensions.richparser"
                | "tl.tlobject" | "tl.custom.message" | "tl.custom.button"
                | "tl.custom.draft" | "tl.custom.file" | "custom.file" => {
                    ("honest", String::new())
                }
                _ => ("generic", String::new()),
            };
        }
    }
    ("generic", String::new())
}

// ---------------------------------------------------------------------------
// Tests / harness
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Telethon errors / events / sessions / BinaryReader / helpers,
// Ethene emoji + .atx packages, runtime Section/Modules/Account/Loop.
// ---------------------------------------------------------------------------

#[pyclass(module = "telethon.errors.rpcerrorlist", name = "RPCError", extends = pyo3::exceptions::PyException, subclass)]
pub struct RPCError {
    #[pyo3(get, set)]
    pub message: String,
    #[pyo3(get, set)]
    pub seconds: i64,
}

#[pymethods]
impl RPCError {
    #[new]
    #[pyo3(signature = (message=None, seconds=0))]
    fn new(message: Option<String>, seconds: Option<i64>) -> Self {
        Self {
            message: message.unwrap_or_default(),
            seconds: seconds.unwrap_or(0),
        }
    }
    fn __str__(&self) -> String {
        if self.message.is_empty() {
            "RPCError".to_string()
        } else {
            self.message.clone()
        }
    }
}

#[pyclass(module = "telethon.errors.rpcerrorlist", name = "FloodWaitError", extends = RPCError, subclass)]
pub struct FloodWaitError;

#[pymethods]
impl FloodWaitError {
    #[new]
    #[pyo3(signature = (message=None, seconds=0))]
    fn new(message: Option<String>, seconds: Option<i64>) -> (Self, RPCError) {
        (
            Self,
            RPCError {
                message: message.unwrap_or_default(),
                seconds: seconds.unwrap_or(0),
            },
        )
    }
}

#[pyclass(module = "telethon.errors.rpcerrorlist", name = "FloodPremiumWaitError", extends = FloodWaitError, subclass)]
pub struct FloodPremiumWaitError;

#[pymethods]
impl FloodPremiumWaitError {
    #[new]
    #[pyo3(signature = (message=None, seconds=0))]
    fn new(
        message: Option<String>,
        seconds: Option<i64>,
    ) -> pyo3::pyclass_init::PyClassInitializer<Self> {
        pyo3::pyclass_init::PyClassInitializer::from(RPCError {
            message: message.unwrap_or_default(),
            seconds: seconds.unwrap_or(0),
        })
        .add_subclass(FloodWaitError)
        .add_subclass(Self)
    }
}

#[pyclass(module = "telethon.errors.rpcerrorlist", name = "SlowModeWaitError", extends = FloodWaitError, subclass)]
pub struct SlowModeWaitError;

#[pymethods]
impl SlowModeWaitError {
    #[new]
    #[pyo3(signature = (message=None, seconds=0))]
    fn new(
        message: Option<String>,
        seconds: Option<i64>,
    ) -> pyo3::pyclass_init::PyClassInitializer<Self> {
        pyo3::pyclass_init::PyClassInitializer::from(RPCError {
            message: message.unwrap_or_default(),
            seconds: seconds.unwrap_or(0),
        })
        .add_subclass(FloodWaitError)
        .add_subclass(Self)
    }
}

#[pyclass(module = "telethon.errors.rpcerrorlist", name = "RcubUnsupportedRawError", extends = RPCError, subclass)]
pub struct RcubUnsupportedRawError;

#[pymethods]
impl RcubUnsupportedRawError {
    #[new]
    #[pyo3(signature = (message=None, seconds=0))]
    fn new(message: Option<String>, seconds: Option<i64>) -> (Self, RPCError) {
        (
            Self,
            RPCError {
                message: message.unwrap_or_default(),
                seconds: seconds.unwrap_or(0),
            },
        )
    }
}

pub const RPC_ERROR_NAMES: &[&str] = &[
    "UsernameOccupiedError", "UsernameInvalidError",
    "UsernameNotOccupiedError", "UsernamePurchaseAvailableError",
    "ChannelsAdminPublicTooMuchError", "MessageIdInvalidError",
    "MsgIdInvalidError", "ChatWriteForbiddenError",
    "ChannelPrivateError", "UserBannedInChannelError",
    "ChatAdminRequiredError", "UserNotParticipantError",
    "MessageNotModifiedError", "PeerIdInvalidError",
    "ChatIdInvalidError", "UserIdInvalidError",
    "BotMethodInvalidError", "ChatSendMediaForbiddenError",
    "MediaCaptionTooLongError", "ServerError", "TimedOutError",
    "TimeoutError", "MediaEmptyError", "FileReferenceExpiredError",
];

pub fn rpc_error_class(
    state: &SharedDeep,
    py: Python<'_>,
    name: &str,
) -> PyResult<Py<PyAny>> {
    match name {
        "RPCError" => return Ok(py.get_type::<RPCError>().into_any().unbind()),
        "FloodWaitError" => {
            return Ok(py.get_type::<FloodWaitError>().into_any().unbind())
        }
        "FloodPremiumWaitError" => {
            return Ok(py.get_type::<FloodPremiumWaitError>().into_any().unbind())
        }
        "SlowModeWaitError" => {
            return Ok(py.get_type::<SlowModeWaitError>().into_any().unbind())
        }
        "RcubUnsupportedRawError" => {
            return Ok(py
                .get_type::<RcubUnsupportedRawError>()
                .into_any()
                .unbind())
        }
        _ => {}
    }
    if !RPC_ERROR_NAMES.contains(&name) {
        return Err(PyAttributeError::new_err(format!(
            "module 'telethon.errors' has no attribute {name:?}"
        )));
    }
    let key = format!("rpc:{name}");
    if let Some(class) = state.cache.lock().unwrap().subclasses.get(&key) {
        return Ok(class.clone_ref(py));
    }
    let base = py.get_type::<RPCError>().into_any();
    let class = make_subclass(py, name, &base, "telethon.errors.rpcerrorlist", &[])?;
    state
        .cache
        .lock()
        .unwrap()
        .subclasses
        .insert(key, class.clone_ref(py));
    Ok(class)
}

#[pyclass(module = "rcub_rust_compat", name = "LoadError", extends = pyo3::exceptions::PyException, subclass)]
pub struct LoadError;

#[pymethods]
impl LoadError {
    #[new]
    #[pyo3(signature = (*_args))]
    fn new(_args: &Bound<'_, PyTuple>) -> Self {
        Self
    }
}

#[pyclass(module = "rcub_rust_compat", name = "Suspend", extends = pyo3::exceptions::PyException, subclass)]
pub struct Suspend;

#[pymethods]
impl Suspend {
    #[new]
    #[pyo3(signature = (*_args))]
    fn new(_args: &Bound<'_, PyTuple>) -> Self {
        Self
    }
}

#[pyclass(module = "ataraxia.runtime.source", name = "SourceError", extends = pyo3::exceptions::PyException, subclass)]
pub struct SourceError {
    #[pyo3(get)]
    pub reason: String,
    #[pyo3(get)]
    pub detail: String,
}

#[pymethods]
impl SourceError {
    #[new]
    #[pyo3(signature = (reason, detail=None))]
    fn new(reason: String, detail: Option<String>) -> Self {
        Self {
            reason,
            detail: detail.unwrap_or_default().chars().take(300).collect(),
        }
    }
    fn __str__(&self) -> String {
        if self.detail.is_empty() {
            self.reason.clone()
        } else {
            format!("{}: {}", self.reason, self.detail)
        }
    }
    fn __repr__(&self) -> String {
        format!("SourceError({:?}, {:?})", self.reason, self.detail)
    }
}

pub fn source_error(py: Python<'_>, reason: &str, detail: &str) -> PyErr {
    match Py::new(
        py,
        SourceError {
            reason: reason.to_string(),
            detail: detail.chars().take(300).collect(),
        },
    ) {
        Ok(instance) => PyErr::from_value(instance.into_any().bind(py).clone()),
        Err(err) => err,
    }
}

#[pyclass(module = "rcub_rust_compat", name = "EventBuilder", subclass)]
pub struct EventBuilder {
    pub _event_type: String,
    pub kwargs: Py<PyDict>,
}

#[pymethods]
impl EventBuilder {
    #[new]
    #[pyo3(signature = (*args, **kwargs))]
    fn new(
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let dict = PyDict::new(py);
        if let Some(kwargs) = kwargs {
            for (key, value) in kwargs.iter() {
                dict.set_item(key, value)?;
            }
        }
        if !args.is_empty() {
            dict.set_item("_args", args)?;
        }
        Ok(Self {
            _event_type: "Event".to_string(),
            kwargs: dict.unbind(),
        })
    }
    #[getter]
    fn _event_type(slf: Bound<'_, Self>) -> String {
        slf.get_type()
            .getattr("_event_type_name")
            .and_then(|v| v.extract::<String>())
            .unwrap_or_else(|_| slf.borrow()._event_type.clone())
    }
    #[getter]
    fn kwargs(&self, py: Python<'_>) -> Py<PyDict> {
        self.kwargs.clone_ref(py)
    }
    fn __getattr__(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        match self.kwargs.bind(py).get_item(name)? {
            Some(value) => Ok(value.unbind()),
            None => Err(PyAttributeError::new_err(name.to_string())),
        }
    }
    fn __call__(&self, py: Python<'_>, func: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let bound = func.bind(py);
        bound.setattr("_event_builder", self._event_type.clone())?;
        bound.setattr("is_event_handler", true)?;
        Ok(func)
    }
    fn __repr__(&self) -> String {
        format!("events.{}()", self._event_type)
    }
}

#[pyclass(module = "telethon.extensions", name = "BinaryReader", subclass)]
pub struct BinaryReader {
    pub data: Vec<u8>,
    pub pos: usize,
}

impl BinaryReader {
    fn take(&mut self, count: usize) -> PyResult<Vec<u8>> {
        if self.pos + count > self.data.len() {
            return Err(pyo3::exceptions::PyEOFError::new_err(
                "BinaryReader: out of data",
            ));
        }
        let slice = self.data[self.pos..self.pos + count].to_vec();
        self.pos += count;
        Ok(slice)
    }
}

#[pymethods]
impl BinaryReader {
    #[new]
    #[pyo3(signature = (data=None))]
    fn new(data: Option<Vec<u8>>) -> Self {
        Self {
            data: data.unwrap_or_default(),
            pos: 0,
        }
    }
    #[pyo3(signature = (count=None))]
    fn read(&mut self, py: Python<'_>, count: Option<usize>) -> PyResult<Py<PyAny>> {
        let count = count.unwrap_or(self.data.len() - self.pos);
        let bytes = self.take(count)?;
        Ok(PyBytes::new(py, &bytes).into_any().unbind())
    }
    #[pyo3(signature = (signed=None))]
    fn read_int(&mut self, signed: Option<bool>) -> PyResult<i64> {
        let bytes = self.take(4)?;
        let raw = i32::from_le_bytes(bytes.try_into().unwrap());
        Ok(if signed.unwrap_or(true) {
            raw as i64
        } else {
            raw as u32 as i64
        })
    }
    #[pyo3(signature = (signed=None))]
    fn read_long(&mut self, signed: Option<bool>) -> PyResult<i64> {
        let bytes = self.take(8)?;
        let raw = i64::from_le_bytes(bytes.try_into().unwrap());
        let _ = signed;
        Ok(raw)
    }
    fn read_float(&mut self) -> PyResult<f32> {
        let bytes = self.take(4)?;
        Ok(f32::from_le_bytes(bytes.try_into().unwrap()))
    }
    fn read_double(&mut self) -> PyResult<f64> {
        let bytes = self.take(8)?;
        Ok(f64::from_le_bytes(bytes.try_into().unwrap()))
    }
    #[pyo3(signature = (bits=128, signed=false))]
    fn read_large_int(
        &mut self,
        py: Python<'_>,
        bits: usize,
        signed: bool,
    ) -> PyResult<Py<PyAny>> {
        let bytes = self.take(bits / 8)?;
        let int_type = py.get_type::<pyo3::types::PyInt>();
        let kwargs = PyDict::new(py);
        kwargs.set_item("signed", signed)?;
        Ok(int_type
            .call_method(
                "from_bytes",
                (PyBytes::new(py, &bytes), "little"),
                Some(&kwargs),
            )?
            .unbind())
    }
    fn tgread_bytes(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let first = self.take(1)?[0] as usize;
        let (length, padding) = if first == 254 {
            let raw = self.take(3)?;
            (
                raw[0] as usize | (raw[1] as usize) << 8 | (raw[2] as usize) << 16,
                0usize,
            )
        } else {
            (first, (4 - (first + 1) % 4) % 4)
        };
        let bytes = self.take(length)?;
        if padding > 0 {
            let _ = self.take(padding.min(self.data.len() - self.pos));
        } else if length >= 254 {
            let pad = (4 - length % 4) % 4;
            let _ = self.take(pad.min(self.data.len() - self.pos));
        }
        Ok(PyBytes::new(py, &bytes).into_any().unbind())
    }
    fn tgread_string(&mut self, py: Python<'_>) -> PyResult<String> {
        let bytes = self.tgread_bytes(py)?;
        let bound = bytes.bind(py);
        let raw = bound.cast::<PyBytes>()?.as_bytes();
        Ok(String::from_utf8_lossy(raw).to_string())
    }
    fn tell(&self) -> usize {
        self.pos
    }
    #[pyo3(signature = (position, whence=0))]
    fn seek(&mut self, position: i64, whence: i64) -> usize {
        let target = match whence {
            1 => self.pos as i64 + position,
            2 => self.data.len() as i64 + position,
            _ => position,
        };
        self.pos = target.clamp(0, self.data.len() as i64) as usize;
        self.pos
    }
    fn get_bytes(&self, py: Python<'_>) -> Py<PyAny> {
        PyBytes::new(py, &self.data).into_any().unbind()
    }
    fn close(&mut self) {}
    fn __enter__(slf: Bound<'_, Self>) -> Bound<'_, Self> {
        slf
    }
    #[pyo3(signature = (*_args))]
    fn __exit__(&mut self, _args: &Bound<'_, PyTuple>) -> bool {
        false
    }
}

#[pyclass(module = "telethon.sessions", name = "MemorySession", subclass)]
pub struct MemorySession {
    pub args: Py<PyTuple>,
    pub kwargs: Py<PyDict>,
}

#[pymethods]
impl MemorySession {
    #[new]
    #[pyo3(signature = (*args, **kwargs))]
    fn new(
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self {
            args: args.clone().unbind(),
            kwargs: kwargs
                .map(|k| k.clone().unbind())
                .unwrap_or_else(|| PyDict::new(py).unbind()),
        }
    }
    fn save(&self, py: Python<'_>) -> Py<PyAny> {
        py.None()
    }
    fn close(&self) {}
    fn delete(&self) -> bool {
        true
    }
    fn set_dc(&self, _dc_id: i64, _server_address: String, _port: i64) {}
}

#[pyclass(module = "telethon.sessions", name = "StringSession", subclass)]
pub struct StringSession {
    #[pyo3(get, set)]
    pub session_string: String,
}

#[pymethods]
impl StringSession {
    #[new]
    #[pyo3(signature = (session_string=None))]
    fn new(session_string: Option<String>) -> Self {
        Self {
            session_string: session_string.unwrap_or_default(),
        }
    }
    fn save(&self) -> String {
        self.session_string.clone()
    }
    fn close(&self) {}
    fn delete(&self) -> bool {
        true
    }
}

#[pyclass(module = "telethon.sessions", name = "SQLiteSession", subclass)]
pub struct SQLiteSession {
    #[pyo3(get, set)]
    pub session_id: String,
}

#[pymethods]
impl SQLiteSession {
    #[new]
    #[pyo3(signature = (session_id=None))]
    fn new(session_id: Option<String>) -> Self {
        Self {
            session_id: session_id.unwrap_or_default(),
        }
    }
    fn save(&self, py: Python<'_>) -> Py<PyAny> {
        py.None()
    }
    fn close(&self) {}
    fn delete(&self) -> bool {
        true
    }
}

pub type BinarySession = MemorySession;

#[pyclass(module = "telethon", name = "TelegramClient", subclass)]
pub struct TelegramClientStub {
    pub args: Py<PyTuple>,
    pub kwargs: Py<PyDict>,
    #[pyo3(get)]
    pub _rcub_stub: bool,
}

#[pymethods]
impl TelegramClientStub {
    #[new]
    #[pyo3(signature = (*args, **kwargs))]
    fn new(
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        Self {
            args: args.clone().unbind(),
            kwargs: kwargs
                .map(|k| k.clone().unbind())
                .unwrap_or_else(|| PyDict::new(py).unbind()),
            _rcub_stub: true,
        }
    }
    fn __getattr__(&self, name: &str) -> PyResult<Py<PyAny>> {
        Err(PyAttributeError::new_err(format!(
            "TelegramClient is a compat stub; the kernel owns the \
             real client (no attribute {name:?})"
        )))
    }
    fn __repr__(&self) -> &'static str {
        "<TelegramClient compat stub>"
    }
}

#[pyfunction]
fn generate_random_long() -> i64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mixed = nanos ^ (nanos << 17) ^ (std::process::id() as u64) << 32;
    mixed as i64
}

#[pyfunction]
fn add_surrogate(text: String) -> String {
    text.chars()
        .flat_map(|ch| {
            let code = ch as u32;
            if code > 0xFFFF {
                let v = code - 0x10000;
                vec![
                    char::from_u32(0xD800 + (v >> 10)).unwrap_or(ch),
                    char::from_u32(0xDC00 + (v & 0x3FF)).unwrap_or(ch),
                ]
            } else {
                vec![ch]
            }
        })
        .collect()
}

#[pyfunction]
fn del_surrogate(text: String) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let code = ch as u32;
        if (0xD800..0xDC00).contains(&code) {
            if let Some(next) = chars.peek() {
                let next_code = *next as u32;
                if (0xDC00..0xE000).contains(&next_code) {
                    chars.next();
                    let combined =
                        0x10000 + ((code - 0xD800) << 10) + (next_code - 0xDC00);
                    if let Some(combined) = char::from_u32(combined) {
                        out.push(combined);
                        continue;
                    }
                }
            }
        }
        out.push(ch);
    }
    out
}

#[pyfunction]
#[pyo3(signature = (mode=None))]
fn sanitize_parse_mode(py: Python<'_>, mode: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    match mode {
        None => Ok(py.None()),
        Some(mode) => {
            let bound = mode.bind(py);
            if let Ok(text) = bound.extract::<String>() {
                let lowered = text.to_ascii_lowercase();
                if lowered == "html" || lowered == "markdown" || lowered == "md" {
                    return Ok(lowered
                        .replace("md", "markdown")
                        .into_pyobject(py)?
                        .to_owned()
                        .into_any()
                        .unbind());
                }
                return Err(PyValueError::new_err(format!(
                    "unknown parse mode {text:?}"
                )));
            }
            Ok(mode)
        }
    }
}

#[pyfunction]
#[pyo3(signature = (entity, add_mark=false))]
fn get_peer_id(entity: &Bound<'_, PyAny>, add_mark: bool) -> PyResult<i64> {
    let id = if let Ok(id) = entity.extract::<i64>() {
        id
    } else {
        msg_i64(entity, "chat_id")
            .or_else(|| msg_i64(entity, "user_id"))
            .or_else(|| msg_i64(entity, "channel_id"))
            .or_else(|| msg_i64(entity, "id"))
            .ok_or_else(|| {
                PyTypeError::new_err("cannot get peer id from entity")
            })?
    };
    if add_mark && id > 0 {
        let is_channel = msg_bool(entity, "is_channel")
            || entity
                .get_type()
                .name()
                .map(|n| n == "Channel" || n == "PeerChannel")
                .unwrap_or(false);
        let is_group = msg_bool(entity, "is_group")
            || entity
                .get_type()
                .name()
                .map(|n| n == "Chat" || n == "PeerChat")
                .unwrap_or(false);
        if is_channel {
            return Ok(-1_000_000_000_000 - id);
        }
        if is_group {
            return Ok(-id);
        }
    }
    Ok(id)
}

#[pyfunction]
fn get_username(entity: &Bound<'_, PyAny>) -> Option<String> {
    msg_attr(entity, "username").and_then(|v| v.extract::<String>().ok())
}

#[pyfunction]
fn resolve_id(marked_id: i64) -> (i64, &'static str) {
    if marked_id > 0 {
        (marked_id, "user")
    } else if marked_id < -1_000_000_000_000 {
        (-marked_id - 1_000_000_000_000, "channel")
    } else {
        (-marked_id, "chat")
    }
}

// Ethene emoji ---------------------------------------------------------------

#[pyclass(module = "ataraxia.emoji", name = "Emoji")]
pub struct EtheneEmoji {
    #[pyo3(get)]
    pub id: String,
    #[pyo3(get, name = "char")]
    pub char_: String,
}

impl EtheneEmoji {
    fn premium() -> bool {
        std::env::var("RCUB_PREMIUM").map(|v| v == "1").unwrap_or(false)
    }
    fn rendered(&self, premium: bool) -> String {
        if premium {
            format!(
                "<tg-emoji emoji-id=\"{}\">{}</tg-emoji>",
                self.id, self.char_
            )
        } else {
            self.char_.clone()
        }
    }
}

#[pymethods]
impl EtheneEmoji {
    #[new]
    fn new(id: String, char_: String) -> Self {
        Self { id, char_ }
    }
    fn render(&self, premium: bool) -> String {
        self.rendered(premium)
    }
    fn __str__(&self) -> String {
        self.rendered(Self::premium())
    }
    fn __repr__(&self) -> String {
        format!("Emoji({:?}, {:?})", self.id, self.char_)
    }
}

pub const ETHENE_EMOJI_TABLE: &[(&str, &str, &str)] = &[
    ("back", "5807619215321996754", "⬅️"), ("close", "5807692706507399432", "✖️"),
    ("search", "6021451978993834164", "🔎"), ("settings", "6021582331251268218", "⚙"),
    ("edit", "6024110353296660793", "✏️"), ("copy", "6021445064096486884", "💾"),
    ("refresh", "5807900819147724161", "🔄"), ("ok", "6019175208240289774", "✅"),
    ("on", "6041919344995209164", "✅"), ("off", "5776428312414917091", "⭕️"),
    ("add", "5807642902066634351", "➕"), ("remove", "6021413766669801212", "🗑"),
    ("eye", "6024008227564296298", "👁"), ("eye_hidden", "6021869252246510287", "👁"),
    ("locked", "6019568309417023812", "🔐"), ("key", "6019290828759898301", "🔑"),
    ("info", "6019094432790354513", "💬"), ("warning", "6019102674832595118", "⚠️"),
    ("module", "6024065724291488135", "🧩"), ("package", "6024106569430472546", "📦"),
    ("library", "6021836189588265800", "📖"), ("folder", "6021375494216226506", "📁"),
    ("clipboard", "6026092845775985022", "📋"), ("number", "5807558162361884395", "#️⃣"),
    ("text", "6026269596565117758", "🔠"), ("choice", "6025946567779818123", "🎛"),
    ("link", "6021452855167164269", "⛓️"), ("user", "6024039683904772353", "👤"),
    ("bot", "6019462434178211398", "📱"), ("users", "6021690418398239007", "👥"),
    ("desktop", "6021607757457660145", "🖥"), ("placeholder", "6026071147601204905", "⬜️"),
    ("page", "6021741567163767583", "💾"), ("question", "5807800879553715710", "❓"),
    ("error", "6028583295447472629", "🛑"), ("crash", "6019096215201784210", "😖"),
    ("thumb", "6023940002008799618", "👍"), ("download", "6021856393114426113", "📥"),
    ("speed", "6023761060786346622", "⚡️"), ("uptime", "5807427071370075099", "⏱"),
    ("clock", "6025866767287457872", "🕓"), ("infinity", "5807492732830097459", "♾"),
    ("load", "6021384767050618542", "🔥"), ("keyboard", "6021741116192201252", "⌨️"),
    ("rights", "6021868492037298942", "🛡"), ("help", "6021620268697393273", "ℹ️"),
    ("list_item", "6028549648673675429", "🔸"), ("idle", "6028342760099026706", "⚪️"),
    ("ataraxia", "6023920889404332279", "⛈️"), ("logs", "5936143551854285132", "📊"),
    ("ping", "5920515922505765329", "⚡"), ("up", "5807601906603792598", "⬆️"),
    ("down", "5807510999326006028", "⬇️"), ("exclamation", "5807700854060357972", "❗️"),
    ("symbols", "5807809374999025725", "🔣"), ("hourglass", "5807879906951960923", "⌛️"),
    ("globe", "5807928135139728476", "🌐"), ("nothing", "6019130940012370273", "💬"),
    ("chat", "6019151079114021083", "💬"), ("stderr", "6019155812167981039", "💬"),
    ("crown", "6021428854889913572", "👑"), ("point_up", "6021440232258279270", "👆"),
    ("scroll", "6021454607513819417", "📜"), ("eyes", "6021517988346206310", "👀"),
    ("bell", "6021536113108196448", "🔔"), ("label", "6021594546138257831", "🏷"),
    ("megaphone", "6021726637857446455", "📣"), ("outbox", "6021773809483258483", "📤"),
    ("party", "6023579259115674297", "🎉"), ("calendar", "6023880246128810031", "📅"),
    ("wave", "6023985511482268644", "👋"), ("print", "6026306644953012956", "🔣"),
    ("wand", "6026349903863619779", "🪄"), ("language", "6030768072296502910", "💬"),
    ("alarm", "6032604359794104706", "⏰"), ("keycap_1", "6035214020577859654", "1️⃣"),
    ("keycap_2", "6032932813123098123", "2️⃣"), ("keycap_3", "6035205087045884098", "3️⃣"),
    ("keycap_4", "6033086216470010273", "4️⃣"), ("keycap_5", "6032910401983747786", "5️⃣"),
    ("logo_1", "5404651863054260920", "⛈️"), ("logo_2", "5404474175962258931", "⛈️"),
    ("logo_3", "5404590359122581779", "⛈️"), ("logo_4", "5404537174542560251", "⛈️"),
];

pub const ETHENE_EMOJI_ALIASES: &[(&str, &str)] = &[
    ("cancel", "close"), ("failed", "crash"), ("done", "thumb"),
    ("storm", "ataraxia"), ("channel", "megaphone"), ("open", "folder"),
    ("install", "download"), ("skip", "close"), ("bullets", "list_item"),
    ("topic", "logs"), ("topic_icon", "logs"), ("c", "desktop"),
    ("cpp", "desktop"), ("node", "desktop"),
];

#[pyfunction]
#[pyo3(signature = (text, premium=false))]
fn emoji_render_text(py: Python<'_>, text: String, premium: bool) -> PyResult<String> {
    let re = PyModule::import(py, "re")?;
    let mut out = text.clone();
    for (name, id, char_) in ETHENE_EMOJI_TABLE {
        let rendered = if premium {
            format!("<tg-emoji emoji-id=\"{id}\">{char_}</tg-emoji>")
        } else {
            char_.to_string()
        };
        out = out.replace(&format!("{{e.{name}}}"), &rendered);
    }
    for (alias, target) in ETHENE_EMOJI_ALIASES {
        if let Some((_, id, char_)) =
            ETHENE_EMOJI_TABLE.iter().find(|(n, _, _)| n == target)
        {
            let rendered = if premium {
                format!("<tg-emoji emoji-id=\"{id}\">{char_}</tg-emoji>")
            } else {
                char_.to_string()
            };
            out = out.replace(&format!("{{e.{alias}}}"), &rendered);
        }
    }
    let _ = re;
    Ok(out)
}

#[pyfunction]
fn emoji_plain(py: Python<'_>, text: String) -> PyResult<String> {
    let re = PyModule::import(py, "re")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("flags", re.getattr("S")?)?;
    let result = re.getattr("sub")?.call(
        (
            r"<(?:tg-emoji|emoji)\b[^>]*>(.*?)</(?:tg-emoji|emoji)>",
            r"\1",
            text,
        ),
        Some(&kwargs),
    )?;
    result.extract()
}

// Ethene runtime helpers -----------------------------------------------------

#[pyclass(module = "ataraxia.runtime.module", name = "Section")]
pub struct EtheneSection {
    pub owner: String,
    pub store: DbStore,
}

#[pymethods]
impl EtheneSection {
    #[new]
    fn new(owner: String) -> Self {
        Self {
            owner,
            store: ftg_shared_store(),
        }
    }
    fn __getitem__(&self, py: Python<'_>, key: String) -> PyResult<Py<PyAny>> {
        let value = self
            .store
            .lock()
            .unwrap()
            .get(&(self.owner.clone(), key.clone()))
            .map(|value| value.clone_ref(py));
        match value {
            Some(value) => Ok(value),
            None => Err(pyo3::exceptions::PyKeyError::new_err(key)),
        }
    }
    fn __setitem__(&self, py: Python<'_>, key: String, value: Py<PyAny>) -> PyResult<()> {
        let _ = py;
        self.store
            .lock()
            .unwrap()
            .insert((self.owner.clone(), key), value);
        Ok(())
    }
    fn __delitem__(&self, key: String) -> PyResult<()> {
        let removed = self
            .store
            .lock()
            .unwrap()
            .remove(&(self.owner.clone(), key.clone()));
        if removed.is_none() {
            return Err(pyo3::exceptions::PyKeyError::new_err(key));
        }
        Ok(())
    }
    fn __contains__(&self, key: String) -> bool {
        self.store
            .lock()
            .unwrap()
            .contains_key(&(self.owner.clone(), key))
    }
    #[pyo3(signature = (key, default=None))]
    fn get(
        &self,
        py: Python<'_>,
        key: String,
        default: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        match self.__getitem__(py, key) {
            Ok(value) => Ok(value),
            Err(_) => Ok(default.unwrap_or_else(|| py.None())),
        }
    }
    fn live(
        &self,
        py: Python<'_>,
        key: String,
        default: Py<PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let bound = default.bind(py);
        let is_dict = bound.is_instance_of::<PyDict>();
        let is_list = bound.is_instance_of::<PyList>();
        if !is_dict && !is_list {
            return Err(PyTypeError::new_err(
                "live() default must be a list or dict",
            ));
        }
        let database = Database {
            store: self.store.clone(),
            owner: None,
        };
        database.pointer(
            py,
            self.owner.clone(),
            Some(key.into_pyobject(py)?.to_owned().into_any().unbind()),
            Some(default),
            None,
        )
    }
}

#[pyclass(module = "ataraxia.runtime.module", name = "Modules")]
pub struct EtheneModules;

#[pymethods]
impl EtheneModules {
    #[new]
    fn new() -> Self {
        Self
    }
    fn get(&self, py: Python<'_>, _id: String) -> Py<PyAny> {
        py.None()
    }
    fn __iter__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        Ok(PyList::empty(py)
            .call_method0("__iter__")?
            .unbind())
    }
    fn __len__(&self) -> usize {
        0
    }
}

#[pyclass(module = "ataraxia.runtime.context", name = "Account")]
pub struct EtheneAccount {
    #[pyo3(get, set)]
    pub id: i64,
    #[pyo3(get, set)]
    pub premium: bool,
}

#[pymethods]
impl EtheneAccount {
    #[new]
    #[pyo3(signature = (id=0))]
    fn new(id: Option<i64>) -> Self {
        Self {
            id: id.unwrap_or(0),
            premium: false,
        }
    }
    #[getter]
    fn me(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let namespace = PyModule::import(py, "types")?
            .getattr("SimpleNamespace")?
            .call0()?;
        namespace.setattr("id", self.id)?;
        namespace.setattr("premium", self.premium)?;
        Ok(namespace.unbind())
    }
    #[getter]
    fn owner_id(&self) -> i64 {
        self.id
    }
}

#[pyclass(module = "ataraxia.runtime.module", name = "Loop", subclass)]
pub struct EtheneLoop {
    #[pyo3(get, set)]
    pub interval: f64,
    pub func: Option<Py<PyAny>>,
}

#[pymethods]
impl EtheneLoop {
    #[new]
    #[pyo3(signature = (interval=60.0, *_args, **_kwargs))]
    fn new(
        interval: Option<f64>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> Self {
        let interval = interval.unwrap_or(60.0);
        Self {
            interval: if interval == 0.0 { 0.1 } else { interval },
            func: None,
        }
    }
    fn __call__(
        mut slf: PyRefMut<'_, Self>,
        py: Python<'_>,
        func: Py<PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let bound = func.bind(py);
        bound.setattr("_rcub_loop", true)?;
        bound.setattr("interval", slf.interval)?;
        slf.func = Some(func.clone_ref(py));
        Ok(func)
    }
    fn start(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::new(
            py,
            true.into_pyobject(py)?.to_owned().into_any(),
        )?
        .into_any())
    }
    fn stop(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.start(py)
    }
    fn restart(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.start(py)
    }
}

// .atx packages ---------------------------------------------------------------

pub const ATX_API: i64 = 1;
pub const ATX_MAX_ARCHIVE: usize = 20 * 1024 * 1024;
pub const ATX_MAX_TREE: usize = 20 * 1024 * 1024;
pub const ATX_MAX_FILE: usize = 5 * 1024 * 1024;
pub const ATX_MAX_FILES: usize = 500;
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

#[pyclass(module = "ataraxia.runtime.source", name = "Meta")]
#[derive(Clone, Default)]
pub struct EtheneMeta {
    #[pyo3(get, set)]
    pub id: String,
    #[pyo3(get, set)]
    pub name: String,
    #[pyo3(get, set)]
    pub version: String,
    #[pyo3(get, set)]
    pub author: String,
    #[pyo3(get, set)]
    pub description: String,
    #[pyo3(get, set)]
    pub banner: String,
    #[pyo3(get, set)]
    pub icon: String,
    #[pyo3(get, set)]
    pub dependencies: Vec<String>,
    #[pyo3(get, set)]
    pub system_packages: Vec<String>,
    #[pyo3(get, set)]
    pub requires_python: String,
    #[pyo3(get, set)]
    pub needs: Vec<String>,
    #[pyo3(get, set)]
    pub replaces: String,
}

#[pymethods]
impl EtheneMeta {
    #[new]
    #[pyo3(signature = (id, name=None, version=None, author=None, description=None, banner=None, icon=None, dependencies=None, system_packages=None, requires_python=None, needs=None, replaces=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        id: String,
        name: Option<String>,
        version: Option<String>,
        author: Option<String>,
        description: Option<String>,
        banner: Option<String>,
        icon: Option<String>,
        dependencies: Option<Vec<String>>,
        system_packages: Option<Vec<String>>,
        requires_python: Option<String>,
        needs: Option<Vec<String>>,
        replaces: Option<String>,
    ) -> Self {
        Self {
            name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone()),
            id,
            version: version.unwrap_or_default(),
            author: author.unwrap_or_default(),
            description: description.unwrap_or_default(),
            banner: banner.unwrap_or_default(),
            icon: icon.unwrap_or_default(),
            dependencies: dependencies.unwrap_or_default(),
            system_packages: system_packages.unwrap_or_default(),
            requires_python: requires_python.unwrap_or_default(),
            needs: needs.unwrap_or_default(),
            replaces: replaces.unwrap_or_default(),
        }
    }
    fn __repr__(&self) -> String {
        format!("Meta(id={:?}, name={:?})", self.id, self.name)
    }
}

fn zstd_run(py: Python<'_>, args: &[&str], input: &[u8]) -> PyResult<Vec<u8>> {
    // In-process zstd (crate), no system binary dependency.
    let decompress = args.iter().any(|a| *a == "-d");
    let result = if decompress {
        zstd::bulk::decompress(input, ATX_MAX_TREE)
    } else {
        zstd::bulk::compress(input, 10)
    };
    result.map_err(|err| {
        source_error(py, "bad_archive", &format!("zstd: {err}"))
    })
}

fn atx_clean_path(py: Python<'_>, name: &str) -> PyResult<String> {
    let parts: Vec<&str> = name
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if name.starts_with('/')
        || name.contains('\\')
        || name.contains('\0')
        || parts.contains(&"..")
    {
        return Err(source_error(
            py,
            "bad_archive",
            &format!("{name}: bad path"),
        ));
    }
    if name.len() > 1024 || parts.iter().any(|part| part.len() > 255) {
        return Err(source_error(
            py,
            "bad_archive",
            &format!("the path is too long: {name}"),
        ));
    }
    Ok(parts.join("/"))
}

fn atx_is_junk(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    parts.iter().any(|part| {
        matches!(*part, "__pycache__" | ".git" | "__MACOSX" | ".DS_Store")
    }) || path.ends_with(".pyc")
        || parts.last().map(|p| p.starts_with("._")).unwrap_or(false)
}

fn parse_tar(py: Python<'_>, raw: &[u8]) -> PyResult<Vec<(String, Vec<u8>, u8)>> {
    let mut entries = Vec::new();
    let mut offset = 0usize;
    let mut long_name: Option<String> = None;
    let mut pax_path: Option<String> = None;
    while offset + 512 <= raw.len() {
        let header = &raw[offset..offset + 512];
        if header.iter().all(|byte| *byte == 0) {
            break;
        }
        let field = |start: usize, len: usize| -> String {
            let slice = &header[start..start + len];
            let end = slice.iter().position(|b| *b == 0).unwrap_or(len);
            String::from_utf8_lossy(&slice[..end]).trim().to_string()
        };
        let mut name = field(0, 100);
        let prefix = field(345, 155);
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let size_text = field(124, 12);
        let size = usize::from_str_radix(size_text.trim(), 8).map_err(|_| {
            source_error(py, "bad_archive", "bad tar size field")
        })?;
        let typeflag = header[156];
        let data_start = offset + 512;
        if data_start + size > raw.len() {
            return Err(source_error(py, "bad_archive", "truncated tar"));
        }
        let data = raw[data_start..data_start + size].to_vec();
        offset = data_start + size.div_ceil(512) * 512;
        match typeflag {
            b'L' => {
                long_name = Some(
                    String::from_utf8_lossy(&data)
                        .trim_end_matches('\0')
                        .to_string(),
                );
            }
            b'x' | b'g' => {
                // PAX extended header: "len key=value\n" records.
                let text = String::from_utf8_lossy(&data);
                for record in text.split('\n') {
                    if let Some((_, rest)) = record.split_once(' ') {
                        if let Some((key, value)) = rest.split_once('=') {
                            if key == "path" {
                                pax_path = Some(value.to_string());
                            }
                        }
                    }
                }
            }
            _ => {
                let final_name = pax_path
                    .take()
                    .or_else(|| long_name.take())
                    .unwrap_or(name);
                entries.push((final_name, data, typeflag));
            }
        }
    }
    Ok(entries)
}

fn write_tar(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, data) in files {
        let mut header = [0u8; 512];
        let name_bytes = path.as_bytes();
        let (name_part, prefix_part) = if name_bytes.len() <= 100 {
            (name_bytes, &[][..])
        } else {
            // Split into prefix/name at a '/' for ustar.
            let mut split = None;
            for (index, byte) in name_bytes.iter().enumerate() {
                if *byte == b'/'
                    && index <= 155
                    && name_bytes.len() - index - 1 <= 100
                {
                    split = Some(index);
                }
            }
            match split {
                Some(index) => (&name_bytes[index + 1..], &name_bytes[..index]),
                None => (&name_bytes[..100], &[][..]),
            }
        };
        header[..name_part.len()].copy_from_slice(name_part);
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        let size_text = format!("{:011o}\0", data.len());
        header[124..136].copy_from_slice(size_text.as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        if !prefix_part.is_empty() {
            header[345..345 + prefix_part.len()].copy_from_slice(prefix_part);
        }
        let checksum: u32 = header.iter().map(|byte| *byte as u32).sum();
        let checksum_text = format!("{checksum:06o}\0 ");
        header[148..156].copy_from_slice(checksum_text.as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        let padding = (512 - data.len() % 512) % 512;
        out.extend(std::iter::repeat_n(0u8, padding));
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

fn atx_read_meta(py: Python<'_>, data: &[u8]) -> PyResult<EtheneMeta> {
    let text = String::from_utf8_lossy(data)
        .trim_start_matches('\u{feff}')
        .to_string();
    if std::str::from_utf8(data).is_err() {
        return Err(source_error(py, "bad_unicode", "module.toml"));
    }
    // Use Python tomllib when available; fall back to subset parser.
    let doc: Py<PyDict> = match PyModule::import(py, "tomllib") {
        Ok(tomllib) => match tomllib.getattr("loads")?.call1((text.clone(),)) {
            Ok(doc) => doc.cast::<PyDict>()?.clone().unbind(),
            Err(err) => {
                return Err(source_error(py, "bad_meta", &err.to_string()));
            }
        },
        Err(_) => {
            let dict = PyDict::new(py);
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((key, raw)) = line.split_once('=') else {
                    return Err(source_error(py, "bad_meta", line));
                };
                let ast = PyModule::import(py, "ast")?;
                let value = ast
                    .getattr("literal_eval")?
                    .call1((raw.trim(),))
                    .map_err(|_| {
                        source_error(py, "bad_meta", &format!("{key}: {raw}"))
                    })?;
                dict.set_item(key.trim(), value)?;
            }
            dict.unbind()
        }
    };
    let doc = doc.bind(py);
    let api = doc.get_item("api")?;
    let api_ok = api
        .as_ref()
        .map(|value| {
            value.extract::<i64>().map(|v| v == ATX_API).unwrap_or(false)
                && !value.is_instance_of::<pyo3::types::PyBool>()
        })
        .unwrap_or(false);
    if !api_ok {
        let detail = match &api {
            None => "missing".to_string(),
            Some(value) => value
                .repr()
                .map(|r| r.to_string())
                .unwrap_or_default(),
        };
        return Err(source_error(py, "bad_api", &detail));
    }
    const STR_FIELDS: &[&str] = &[
        "id", "name", "version", "author", "description", "banner",
        "icon", "requires-python", "replaces",
    ];
    const LIST_FIELDS: &[&str] = &["dependencies", "system-packages", "needs"];
    for (key, _) in doc.iter() {
        let key: String = key.extract()?;
        if key != "api"
            && !STR_FIELDS.contains(&key.as_str())
            && !LIST_FIELDS.contains(&key.as_str())
        {
            return Err(source_error(py, "unknown_field", &key));
        }
    }
    let get_str = |key: &str| -> PyResult<String> {
        match doc.get_item(key)? {
            None => Ok(String::new()),
            Some(value) => value.extract::<String>().map_err(|_| {
                source_error(py, "bad_meta", &format!("{key}: must be a string"))
            }),
        }
    };
    let get_list = |key: &str| -> PyResult<Vec<String>> {
        match doc.get_item(key)? {
            None => Ok(Vec::new()),
            Some(value) => value.extract::<Vec<String>>().map_err(|_| {
                source_error(
                    py,
                    "bad_meta",
                    &format!("{key}: must be a list of strings"),
                )
            }),
        }
    };
    let module_id = get_str("id")?;
    let id_ok = module_id.len() >= 2
        && module_id.len() <= 32
        && module_id
            .chars()
            .next()
            .map(|c| c.is_ascii_lowercase())
            .unwrap_or(false)
        && module_id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !id_ok {
        let detail = if module_id.is_empty() {
            "missing".to_string()
        } else {
            format!("{module_id:?}")
        };
        return Err(source_error(py, "bad_id", &detail));
    }
    let name = get_str("name")?;
    Ok(EtheneMeta {
        name: if name.is_empty() { module_id.clone() } else { name },
        id: module_id,
        version: get_str("version")?,
        author: get_str("author")?,
        description: get_str("description")?,
        banner: get_str("banner")?,
        icon: get_str("icon")?,
        dependencies: get_list("dependencies")?,
        system_packages: get_list("system-packages")?,
        requires_python: get_str("requires-python")?,
        needs: get_list("needs")?,
        replaces: get_str("replaces")?,
    })
}

fn atx_check_python(py: Python<'_>, path: &str, data: &[u8]) -> PyResult<()> {
    if std::str::from_utf8(data).is_err() {
        return Err(source_error(py, "bad_unicode", path));
    }
    let ast = PyModule::import(py, "ast")?;
    let tree = ast
        .getattr("parse")?
        .call1((PyBytes::new(py, data), path))
        .map_err(|err| source_error(py, "syntax", &format!("{path}: {err}")))?;
    let builtins = PyModule::import(py, "builtins")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("dont_inherit", true)?;
    builtins
        .getattr("compile")?
        .call((tree.clone(), path, "exec"), Some(&kwargs))
        .map_err(|err| source_error(py, "syntax", &format!("{path}: {err}")))?;
    let depth = path.matches('/').count() + 1;
    let import_from = ast.getattr("ImportFrom")?;
    for node in ast.getattr("walk")?.call1((tree,))?.try_iter()? {
        let node = node?;
        if node.is_instance(&import_from)? {
            let level: usize = node.getattr("level")?.extract().unwrap_or(0);
            if level > depth {
                let lineno: i64 =
                    node.getattr("lineno")?.extract().unwrap_or(0);
                return Err(source_error(
                    py,
                    "outside_import",
                    &format!("{path}:{lineno}"),
                ));
            }
        }
    }
    Ok(())
}

fn atx_package(
    py: Python<'_>,
    files: &[(String, Vec<u8>)],
) -> PyResult<EtheneMeta> {
    let names: HashSet<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    let missing: Vec<&str> = ["module.toml", "__init__.py"]
        .into_iter()
        .filter(|needed| !names.contains(needed))
        .collect();
    if !missing.is_empty() {
        return Err(source_error(
            py,
            "not_a_module",
            &format!("no {}", missing.join(", ")),
        ));
    }
    let meta_data = files
        .iter()
        .find(|(p, _)| p == "module.toml")
        .map(|(_, data)| data.clone())
        .unwrap();
    let meta = atx_read_meta(py, &meta_data)?;
    for (path, data) in files {
        if path.ends_with(".py") {
            atx_check_python(py, path, data)?;
        }
    }
    Ok(meta)
}

pub fn atx_read_impl(
    py: Python<'_>,
    data: &[u8],
) -> PyResult<(Vec<(String, Vec<u8>)>, EtheneMeta)> {
    if data.len() > ATX_MAX_ARCHIVE {
        return Err(source_error(
            py,
            "archive_too_big",
            &format!("the limit is {ATX_MAX_ARCHIVE} bytes"),
        ));
    }
    if !data.starts_with(&ZSTD_MAGIC) {
        let head = String::from_utf8_lossy(data)
            .trim_start()
            .chars()
            .take(9)
            .collect::<String>()
            .to_ascii_lowercase();
        if head.starts_with("<!doctype") || head.starts_with("<html") {
            return Err(source_error(py, "web_page", ""));
        }
        let reason = if std::str::from_utf8(data).is_ok()
            && !data.is_empty()
            && !data.contains(&0)
        {
            "old_format"
        } else {
            "not_atx"
        };
        return Err(source_error(py, reason, ""));
    }
    let raw = zstd_run(py, &["-d", "-c", "-q"], data)?;
    if raw.len() > ATX_MAX_TREE + ATX_MAX_FILES * 4096 {
        return Err(source_error(py, "archive_too_big", "too much data in it"));
    }
    let entries = parse_tar(py, &raw)?;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total = 0usize;
    for (name, content, typeflag) in entries {
        let path = atx_clean_path(py, &name)?;
        if atx_is_junk(&path) || typeflag == b'5' {
            continue;
        }
        if path.is_empty() || !matches!(typeflag, b'0' | 0) {
            return Err(source_error(
                py,
                "bad_archive",
                &format!("{name}: not a regular file"),
            ));
        }
        if files.iter().any(|(p, _)| p == &path) {
            return Err(source_error(
                py,
                "bad_archive",
                &format!("{path}: comes twice"),
            ));
        }
        if content.len() > ATX_MAX_FILE {
            return Err(source_error(
                py,
                "file_too_big",
                &format!("{path}: the limit is {ATX_MAX_FILE} bytes"),
            ));
        }
        total += content.len();
        if total > ATX_MAX_TREE {
            return Err(source_error(py, "archive_too_big", "too much data in it"));
        }
        if files.len() >= ATX_MAX_FILES {
            return Err(source_error(
                py,
                "too_many_files",
                &format!("the limit is {ATX_MAX_FILES}"),
            ));
        }
        files.push((path, content));
    }
    let names: HashSet<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    if !(names.contains("module.toml") && names.contains("__init__.py")) {
        let tops: HashSet<&str> = files
            .iter()
            .map(|(p, _)| p.split('/').next().unwrap_or(""))
            .collect();
        if tops.len() == 1 {
            let top = format!("{}/", tops.into_iter().next().unwrap());
            files = files
                .into_iter()
                .map(|(path, content)| {
                    (
                        path.strip_prefix(&top).unwrap_or(&path).to_string(),
                        content,
                    )
                })
                .collect();
        }
    }
    let meta = atx_package(py, &files)?;
    Ok((files, meta))
}

fn files_to_py(
    py: Python<'_>,
    files: &[(String, Vec<u8>)],
) -> PyResult<Py<PyAny>> {
    let dict = PyDict::new(py);
    for (path, content) in files {
        dict.set_item(path, PyBytes::new(py, content))?;
    }
    Ok(dict.into_any().unbind())
}

fn files_from_py(
    py: Python<'_>,
    files: &Bound<'_, PyAny>,
) -> PyResult<Vec<(String, Vec<u8>)>> {
    let dict = files.cast::<PyDict>().map_err(|_| {
        PyTypeError::new_err("files must be a dict of path -> bytes")
    })?;
    let mut out = Vec::new();
    for (path, content) in dict.iter() {
        let path: String = path.extract()?;
        let content: Vec<u8> = if let Ok(bytes) = content.cast::<PyBytes>() {
            bytes.as_bytes().to_vec()
        } else if let Ok(text) = content.extract::<String>() {
            text.into_bytes()
        } else {
            return Err(PyTypeError::new_err(format!(
                "{path}: content must be bytes"
            )));
        };
        let _ = py;
        out.push((path, content));
    }
    Ok(out)
}

#[pyfunction]
#[pyo3(name = "read")]
fn atx_read(py: Python<'_>, data: Vec<u8>) -> PyResult<(Py<PyAny>, EtheneMeta)> {
    let (files, meta) = atx_read_impl(py, &data)?;
    Ok((files_to_py(py, &files)?, meta))
}

#[pyfunction]
#[pyo3(name = "pack")]
fn atx_pack(py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut files = files_from_py(py, files)?;
    for (path, _) in &files {
        if path.is_empty() || atx_clean_path(py, path)? != *path {
            return Err(source_error(
                py,
                "bad_archive",
                &format!("{path:?}: bad path"),
            ));
        }
    }
    atx_package(py, &files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let tar = write_tar(&files);
    let compressed = zstd_run(py, &["-10", "-c", "-q"], &tar)?;
    Ok(PyBytes::new(py, &compressed).into_any().unbind())
}

#[pyfunction]
#[pyo3(name = "hash")]
fn atx_hash(py: Python<'_>, files: &Bound<'_, PyAny>) -> PyResult<String> {
    let mut files = files_from_py(py, files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let hashlib = PyModule::import(py, "hashlib")?;
    let tree = hashlib.getattr("sha256")?.call0()?;
    for (path, content) in &files {
        let digest = hashlib
            .getattr("sha256")?
            .call1((PyBytes::new(py, content),))?
            .call_method0("hexdigest")?
            .extract::<String>()?;
        tree.call_method1(
            "update",
            (PyBytes::new(py, format!("{path}\0{digest}\n").as_bytes()),),
        )?;
    }
    tree.call_method0("hexdigest")?.extract()
}

#[pyfunction]
#[pyo3(name = "install", signature = (data, modules_dir=None))]
fn atx_install(
    py: Python<'_>,
    data: Vec<u8>,
    modules_dir: Option<String>,
) -> PyResult<EtheneMeta> {
    let (files, meta) = atx_read_impl(py, &data)?;
    let base = modules_dir
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("modules"));
    let package_dir = base.join(".ataraxia").join(&meta.id);
    std::fs::create_dir_all(&package_dir)
        .map_err(|err| source_error(py, "bad_archive", &err.to_string()))?;
    for (path, content) in &files {
        let target = package_dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| source_error(py, "bad_archive", &err.to_string()))?;
        }
        std::fs::write(&target, content)
            .map_err(|err| source_error(py, "bad_archive", &err.to_string()))?;
    }
    // Locales: locales/<lang>.yml|yaml|json flat tables.
    let mut locales: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (path, content) in &files {
        if path.starts_with("locales/")
            && (path.ends_with(".yml")
                || path.ends_with(".yaml")
                || path.ends_with(".json"))
        {
            let lang = path
                .split('/')
                .nth(1)
                .unwrap_or("")
                .rsplit('.')
                .nth(1)
                .unwrap_or("")
                .to_string();
            let mut table = Vec::new();
            if path.ends_with(".json") {
                if let Ok(parsed) =
                    serde_json::from_slice::<serde_json::Value>(content)
                {
                    if let Some(object) = parsed.as_object() {
                        for (key, value) in object {
                            table.push((
                                key.clone(),
                                value
                                    .as_str()
                                    .map(str::to_string)
                                    .unwrap_or_else(|| value.to_string()),
                            ));
                        }
                    }
                }
            } else {
                for line in String::from_utf8_lossy(content).lines() {
                    if let Some((key, value)) = line.split_once(':') {
                        let key = key.trim();
                        if !key.is_empty()
                            && key.chars().all(|c| {
                                c.is_ascii_alphanumeric()
                                    || matches!(c, '_' | '.' | '-')
                            })
                        {
                            table.push((
                                key.to_string(),
                                value
                                    .trim()
                                    .trim_matches(|c| c == '"' || c == '\'')
                                    .to_string(),
                            ));
                        }
                    }
                }
            }
            if !table.is_empty() {
                locales.push((lang, table));
            }
        }
    }
    let meta_repr = format!(
        "{{'id': {:?}, 'name': {:?}, 'version': {:?}, 'author': {:?}, \
         'description': {:?}, 'banner': {:?}, 'icon': {:?}, \
         'dependencies': {:?}, 'system_packages': {:?}, \
         'requires_python': {:?}, 'needs': {:?}, 'replaces': {:?}}}",
        meta.id, meta.name, meta.version, meta.author, meta.description,
        meta.banner, meta.icon, meta.dependencies, meta.system_packages,
        meta.requires_python, meta.needs, meta.replaces
    );
    let mut shim = format!(
        "# name: {}\n# author: {}\n# version: {}\n# description: {}\n\
         import importlib.util as _ilu\nimport os as _os\nimport sys as _sys\n\
         _pkg_dir = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), '.ataraxia', {:?})\n\
         _spec = _ilu.spec_from_file_location('ataraxia_pkg_{}', _os.path.join(_pkg_dir, '__init__.py'), submodule_search_locations=[_pkg_dir])\n\
         _mod = _ilu.module_from_spec(_spec)\n_sys.modules[_spec.name] = _mod\n\
         _spec.loader.exec_module(_mod)\n\
         from ataraxia.api import Module as _EtheneModuleBase\n\
         for _name in dir(_mod):\n    _obj = getattr(_mod, _name)\n    \
         if isinstance(_obj, type) and issubclass(_obj, _EtheneModuleBase) and _obj is not _EtheneModuleBase:\n        \
         _obj.__module__ = __name__\n        \
         from ataraxia.runtime.source import Meta as _Meta\n        \
         _obj._ethene_meta = _Meta(**{})\n        globals()[_name] = _obj\n",
        meta.name, meta.author, meta.version, meta.description, meta.id,
        meta.id, meta_repr
    );
    if !locales.is_empty() {
        let locales_repr = format!("{locales:?}")
            .replace('[', "{")
            .replace(']', "}");
        // Vec debug is not a dict literal; build it explicitly.
        let mut dict_repr = String::from("{");
        for (lang, table) in &locales {
            dict_repr.push_str(&format!("{lang:?}: {{"));
            for (key, value) in table {
                dict_repr.push_str(&format!("{key:?}: {value:?}, "));
            }
            dict_repr.push_str("}, ");
        }
        dict_repr.push('}');
        let _ = locales_repr;
        shim.push_str(&format!(
            "for _name in list(globals()):\n    _obj = globals()[_name]\n    \
             if isinstance(_obj, type):\n        _obj._ethene_locales = {dict_repr}\n"
        ));
    }
    std::fs::write(base.join(format!("{}.py", meta.id)), shim)
        .map_err(|err| source_error(py, "bad_archive", &err.to_string()))?;
    Ok(meta)
}

// ---------------------------------------------------------------------------
// Deep registration: TL registry modules, inline units tree,
// pointers/database trees, framework surface/tree import-leak
// names, Ethene api/runtime/pack, stub finder.
// ---------------------------------------------------------------------------

fn sys_modules(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
    PyModule::import(py, "sys")?
        .getattr("modules")?
        .cast_into::<PyDict>()
        .map_err(PyErr::from)
}

fn deep_module<'py>(
    py: Python<'py>,
    name: &str,
) -> PyResult<Bound<'py, PyModule>> {
    let modules = sys_modules(py)?;
    if let Ok(Some(existing)) = modules.get_item(name) {
        if let Ok(module) = existing.cast_into::<PyModule>() {
            return Ok(module);
        }
    }
    let module = make_module(py, name)?;
    module.setattr("__path__", PyList::empty(py))?;
    modules.set_item(name, &module)?;
    if let Some((parent_name, attr)) = name.rsplit_once('.') {
        if let Ok(Some(parent)) = modules.get_item(parent_name) {
            let _ = parent.setattr(attr, &module);
        }
    }
    Ok(module)
}

fn logger_for(py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
    Ok(PyModule::import(py, "logging")?
        .getattr("getLogger")?
        .call1((name,))?
        .unbind())
}

fn namespace(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    PyModule::import(py, "types")?
        .getattr("SimpleNamespace")?
        .call0()
}

/// Callable returning an awaitable constant (web stub, etc.).
#[pyclass(module = "rcub_rust_compat")]
pub struct AsyncNoop {
    pub value: Py<PyAny>,
}

#[pymethods]
impl AsyncNoop {
    #[pyo3(signature = (*_args, **_kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(AwaitableValue::new(py, self.value.bind(py).clone())?.into_any())
    }
}

fn async_noop(py: Python<'_>, value: Py<PyAny>) -> PyResult<Py<PyAny>> {
    Ok(Py::new(py, AsyncNoop { value })?.into_any())
}

/// Callable raising NotImplementedError honestly.
#[pyclass(module = "rcub_rust_compat")]
pub struct HonestRaise {
    pub message: String,
}

#[pymethods]
impl HonestRaise {
    #[pyo3(signature = (*_args, **_kwargs))]
    fn __call__(
        &self,
        _args: &Bound<'_, PyTuple>,
        _kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Err(PyNotImplementedError::new_err(self.message.clone()))
    }
}

fn honest_raise(py: Python<'_>, message: &str) -> PyResult<Py<PyAny>> {
    Ok(Py::new(
        py,
        HonestRaise {
            message: message.to_string(),
        },
    )?
    .into_any())
}

fn set_dunder_from(
    py: Python<'_>,
    class: &Bound<'_, PyAny>,
    dunder: &str,
    source: &str,
) {
    let _ = py;
    if let Ok(dict) = class.getattr("__dict__") {
        if let Ok(dict) = dict.cast::<PyDict>() {
            if let Ok(Some(descriptor)) = dict.get_item(source) {
                let _ = class.setattr(dunder, descriptor);
            }
        }
    }
}

fn inline_subclass(
    state: &SharedDeep,
    py: Python<'_>,
    name: &str,
) -> PyResult<Py<PyAny>> {
    let base = match name {
        "BotInlineCall" => inline_subclass(state, py, "InlineCall")?,
        "BotInlineMessage" => inline_subclass(state, py, "BotMessage")?,
        _ => py.get_type::<InlineMessage>().into_any().unbind(),
    };
    let base = base.bind(py).clone();
    cached_subclass(state, py, &format!("inline:{name}"), name, &base, "rcub_rust_compat.inline.types", &[])
}

fn event_builder_class(
    state: &SharedDeep,
    py: Python<'_>,
    name: &str,
) -> PyResult<Py<PyAny>> {
    let base = py.get_type::<EventBuilder>().into_any();
    let marker = name
        .into_pyobject(py)?
        .to_owned()
        .into_any()
        .unbind();
    cached_subclass(
        state,
        py,
        &format!("event:{name}"),
        name,
        &base,
        "telethon.events",
        &[("_event_type_name", marker)],
    )
}

const EVENT_BUILDERS: &[&str] = &[
    "NewMessage", "MessageEdited", "MessageDeleted", "MessageRead",
    "ChatAction", "UserUpdate", "Album", "InlineQuery",
    "CallbackQuery", "JoinRequest", "GuestMessage", "Raw",
];

fn register_telethon(py: Python<'_>, state: &SharedDeep) -> PyResult<()> {
    for top in ["telethon", "herokutl", "hikkatl", "ataraxiatl"] {
        let pkg = deep_module(py, top)?;
        pkg.setattr("__path__", PyList::empty(py))?;
        pkg.add_class::<Button>()?;
        pkg.add("TelegramClient", py.get_type::<TelegramClientStub>())?;
        pkg.add("__version__", "1.0.0+rcub-stub")?;
        pkg.add("_rcub_stub", true)?;
        attach_getattr(py, &pkg, state, "honest", top, "")?;

        let version = deep_module(py, &format!("{top}.version"))?;
        version.add("__version__", "1.0.0+rcub-stub")?;
        version.add("version", "1.0.0+rcub-stub")?;
        attach_getattr(py, &version, state, "honest", &format!("{top}.version"), "")?;

        // events
        let events = deep_module(py, &format!("{top}.events"))?;
        for name in EVENT_BUILDERS {
            events.add(*name, event_builder_class(state, py, name)?)?;
        }
        let stop = cached_subclass(
            state,
            py,
            "event:StopPropagation",
            "StopPropagation",
            &py.get_type::<pyo3::exceptions::PyException>().into_any(),
            "telethon.events",
            &[],
        )?;
        events.add("StopPropagation", stop)?;
        attach_getattr(py, &events, state, "honest", &format!("{top}.events"), "")?;

        // errors
        for suffix in ["errors", "errors.common", "errors.rpcerrorlist"] {
            let errors = deep_module(py, &format!("{top}.{suffix}"))?;
            errors.add("RPCError", py.get_type::<RPCError>())?;
            errors.add("FloodWaitError", py.get_type::<FloodWaitError>())?;
            errors.add(
                "FloodPremiumWaitError",
                py.get_type::<FloodPremiumWaitError>(),
            )?;
            errors.add("SlowModeWaitError", py.get_type::<SlowModeWaitError>())?;
            errors.add(
                "RcubUnsupportedRawError",
                py.get_type::<RcubUnsupportedRawError>(),
            )?;
            attach_getattr(
                py,
                &errors,
                state,
                "errors",
                &format!("{top}.{suffix}"),
                "",
            )?;
        }

        // tl tree
        let tl = deep_module(py, &format!("{top}.tl"))?;
        tl.add("TLObject", py.get_type::<TlObject>())?;
        tl.add("TLRequest", state.tl_request(py)?)?;
        let all = Py::new(
            py,
            AllTlObjects {
                state: state.clone(),
            },
        )?;
        tl.add("alltlobjects", &all)?;
        attach_getattr(py, &tl, state, "honest", &format!("{top}.tl"), "")?;

        let tlobject = deep_module(py, &format!("{top}.tl.tlobject"))?;
        tlobject.add("TLObject", py.get_type::<TlObject>())?;
        tlobject.add("TLRequest", state.tl_request(py)?)?;
        tlobject.add_function(wrap_pyfunction!(tl_vars, &tlobject)?)?;
        attach_getattr(
            py,
            &tlobject,
            state,
            "honest",
            &format!("{top}.tl.tlobject"),
            "",
        )?;

        let mut type_names: Vec<String> =
            state.registry.types.keys().cloned().collect();
        type_names.sort();
        for suffix in ["tl.types", "types"] {
            let types = deep_module(py, &format!("{top}.{suffix}"))?;
            types.setattr("__all__", PyList::new(py, &type_names)?)?;
            // Explicit common names with registry identity.
            for name in [
                "Message", "User", "Chat", "Channel", "PeerUser",
                "PeerChat", "PeerChannel", "MessageEntityMentionName",
            ] {
                if state.registry.types.contains_key(name) {
                    types.add(name, state.type_class(py, name)?)?;
                }
            }
            attach_getattr(
                py,
                &types,
                state,
                "tl_types",
                &format!("{top}.{suffix}"),
                "",
            )?;
        }
        for namespace_name in &state.registry.type_namespaces {
            let module =
                deep_module(py, &format!("{top}.tl.types.{namespace_name}"))?;
            let mut names: Vec<String> = state
                .registry
                .namespaced
                .keys()
                .filter(|(ns, _)| ns == namespace_name)
                .map(|(_, n)| n.clone())
                .collect();
            names.sort();
            module.setattr("__all__", PyList::new(py, &names)?)?;
            attach_getattr(
                py,
                &module,
                state,
                "tl_types_ns",
                &format!("{top}.tl.types.{namespace_name}"),
                namespace_name,
            )?;
        }

        let functions = deep_module(py, &format!("{top}.tl.functions"))?;
        attach_getattr(
            py,
            &functions,
            state,
            "tl_functions",
            &format!("{top}.tl.functions"),
            "",
        )?;
        for namespace_name in &state.registry.function_namespaces {
            if namespace_name == "-" {
                continue;
            }
            let module =
                deep_module(py, &format!("{top}.tl.functions.{namespace_name}"))?;
            let mut names: Vec<String> = state
                .registry
                .functions
                .keys()
                .filter(|(ns, _)| ns == namespace_name)
                .map(|(_, n)| n.clone())
                .collect();
            names.sort();
            module.setattr("__all__", PyList::new(py, &names)?)?;
            attach_getattr(
                py,
                &module,
                state,
                "tl_function_ns",
                &format!("{top}.tl.functions.{namespace_name}"),
                namespace_name,
            )?;
            functions.add(namespace_name.as_str(), &module)?;
        }

        // custom
        for suffix in ["tl.custom", "custom"] {
            let custom = deep_module(py, &format!("{top}.{suffix}"))?;
            custom.add("Message", state.type_class(py, "Message")?)?;
            custom.add("Dialog", generic_named(state, py, "telethon.tl.custom", "Dialog")?)?;
            custom.add("Draft", generic_named(state, py, "telethon.tl.custom", "Draft")?)?;
            custom.add_class::<Button>()?;
            custom.add(
                "RichBuilder",
                generic_named(state, py, "telethon.tl.custom", "RichBuilder")?,
            )?;
            custom.add(
                "File",
                generic_named(state, py, "telethon.tl.custom", "File")?,
            )?;
            attach_getattr(
                py,
                &custom,
                state,
                "honest",
                &format!("{top}.{suffix}"),
                "",
            )?;
        }
        for (suffix, name) in [
            ("tl.custom.message", "Message"),
            ("tl.custom.button", "Button"),
            ("tl.custom.draft", "Draft"),
            ("tl.custom.file", "File"),
            ("custom.file", "File"),
        ] {
            let module = deep_module(py, &format!("{top}.{suffix}"))?;
            if name == "Button" {
                module.add_class::<Button>()?;
            } else if name == "Message" {
                module.add("Message", state.type_class(py, "Message")?)?;
            } else {
                module.add(
                    name,
                    generic_named(state, py, "telethon.tl.custom", name)?,
                )?;
            }
            attach_getattr(
                py,
                &module,
                state,
                "honest",
                &format!("{top}.{suffix}"),
                "",
            )?;
        }

        // sessions
        for suffix in ["sessions", "sessions.binary"] {
            let sessions = deep_module(py, &format!("{top}.{suffix}"))?;
            sessions.add_class::<MemorySession>()?;
            sessions.add_class::<StringSession>()?;
            sessions.add_class::<SQLiteSession>()?;
            sessions.add("BinarySession", py.get_type::<MemorySession>())?;
            for error_name in ["SessionDecryptError", "SessionKeyMissingError"] {
                let class = cached_subclass(
                    state,
                    py,
                    &format!("session:{error_name}"),
                    error_name,
                    &py.get_type::<pyo3::exceptions::PyException>().into_any(),
                    "telethon.sessions",
                    &[],
                )?;
                sessions.add(error_name, class)?;
            }
            attach_getattr(
                py,
                &sessions,
                state,
                "honest",
                &format!("{top}.{suffix}"),
                "",
            )?;
        }

        let hints = deep_module(py, &format!("{top}.hints"))?;
        let typing = PyModule::import(py, "typing")?;
        hints.add("Entity", typing.getattr("Any")?)?;
        hints.add("EntityLike", typing.getattr("Any")?)?;
        attach_getattr(py, &hints, state, "honest", &format!("{top}.hints"), "")?;

        // utils (fixed surface)
        let utils = deep_module(py, &format!("{top}.utils"))?;
        fill_utils(&utils)?;
        utils.add_function(wrap_pyfunction!(get_username, &utils)?)?;
        utils.add("get_usernames", utils.getattr("get_username")?)?;
        utils.add_function(wrap_pyfunction!(get_peer_id, &utils)?)?;
        utils.add_function(wrap_pyfunction!(resolve_id, &utils)?)?;
        utils.add_function(wrap_pyfunction!(sanitize_parse_mode, &utils)?)?;
        utils.add_function(wrap_pyfunction!(add_surrogate, &utils)?)?;
        utils.add_function(wrap_pyfunction!(del_surrogate, &utils)?)?;
        for name in [
            "get_input_user", "get_input_channel", "get_input_chat",
            "get_input_peer", "get_input_entity", "get_peer",
        ] {
            utils.add(
                name,
                honest_raise(
                    py,
                    &format!(
                        "telethon.utils.{name} needs the kernel client; \
                         not available in compat"
                    ),
                )?,
            )?;
        }
        utils.add(
            "parse_phone",
            honest_raise(py, "telethon.utils.parse_phone is not implemented in compat")?,
        )?;
        utils.add(
            "pack_bot_file_id",
            honest_raise(py, "pack_bot_file_id is not implemented in compat")?,
        )?;
        utils.add(
            "resolve_bot_file_id",
            honest_raise(py, "resolve_bot_file_id is not implemented in compat")?,
        )?;
        attach_getattr(py, &utils, state, "honest", &format!("{top}.utils"), "")?;

        // extensions / helpers
        let extensions = deep_module(py, &format!("{top}.extensions"))?;
        extensions.add_class::<BinaryReader>()?;
        attach_getattr(
            py,
            &extensions,
            state,
            "honest",
            &format!("{top}.extensions"),
            "",
        )?;
        for suffix in ["extensions.html", "extensions.markdown", "extensions.richparser"] {
            let module = deep_module(py, &format!("{top}.{suffix}"))?;
            attach_getattr(
                py,
                &module,
                state,
                "honest",
                &format!("{top}.{suffix}"),
                "",
            )?;
        }
        let helpers = deep_module(py, &format!("{top}.helpers"))?;
        helpers.add_function(wrap_pyfunction!(generate_random_long, &helpers)?)?;
        helpers.add_function(wrap_pyfunction!(add_surrogate, &helpers)?)?;
        helpers.add_function(wrap_pyfunction!(del_surrogate, &helpers)?)?;
        helpers.add_function(wrap_pyfunction!(sanitize_parse_mode, &helpers)?)?;
        attach_getattr(
            py,
            &helpers,
            state,
            "honest",
            &format!("{top}.helpers"),
            "",
        )?;
    }
    Ok(())
}

fn generic_named(
    state: &SharedDeep,
    py: Python<'_>,
    module: &str,
    name: &str,
) -> PyResult<Py<PyAny>> {
    state.generic_class(py, module, name)
}

#[pyfunction]
fn tl_vars(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if let Ok(dict) = obj.call_method0("to_dict") {
        return Ok(dict.unbind());
    }
    let _ = py;
    Ok(PyDict::new(py).into_any().unbind())
}

fn fill_inline_tree(
    py: Python<'_>,
    state: &SharedDeep,
    top: &str,
) -> PyResult<()> {
    let inline = deep_module(py, &format!("{top}.inline"))?;
    inline.setattr("__path__", PyList::empty(py))?;
    inline.add_class::<InlineManager>()?;
    inline.add_class::<InlineMessage>()?;
    for name in ["InlineCall", "BotMessage", "BotInlineCall", "BotInlineMessage", "InlineQuery"] {
        inline.add(name, inline_subclass(state, py, name)?)?;
    }
    inline.add_class::<InlineUnit>()?;
    inline.add_class::<InlineResults>()?;
    inline.add_class::<Screen>()?;
    inline.add_class::<InlineMarkupBuilder>()?;

    let core = deep_module(py, &format!("{top}.inline.core"))?;
    core.add_class::<InlineManager>()?;
    core.add_class::<InlineMessage>()?;
    for name in ["InlineCall", "BotMessage", "BotInlineCall", "BotInlineMessage", "InlineQuery"] {
        core.add(name, inline_subclass(state, py, name)?)?;
    }
    core.add_class::<InlineUnit>()?;
    core.add_class::<InlineResults>()?;
    let bot_update_type = cached_subclass(
        state,
        py,
        "inline:BotUpdateType",
        "BotUpdateType",
        &py.get_type::<pyo3::types::PyString>().into_any(),
        "rcub_rust_compat.inline.core",
        &[],
    )?;
    core.add("BotUpdateType", bot_update_type)?;
    core.add("logger", logger_for(py, &format!("{top}.inline.core"))?)?;

    let types = deep_module(py, &format!("{top}.inline.types"))?;
    fill_types(&types)?;
    types.add_class::<InlineMessage>()?;
    for name in ["InlineCall", "BotMessage", "BotInlineCall", "BotInlineMessage", "InlineQuery"] {
        types.add(name, inline_subclass(state, py, name)?)?;
    }
    types.add_class::<InlineUnit>()?;
    types.add_class::<InlineResults>()?;
    types.add_class::<Screen>()?;
    for markup_name in ["HerokuReplyMarkup", "HikkaReplyMarkup", "ataraxiaReplyMarkup"] {
        let markup = cached_subclass(
            state,
            py,
            &format!("markup:{markup_name}"),
            markup_name,
            &py.get_type::<MarkupRows>().into_any(),
            "rcub_rust_compat.inline.types",
            &[],
        )?;
        types.add(markup_name, markup)?;
    }

    let utils = deep_module(py, &format!("{top}.inline.utils"))?;
    utils.add_class::<InlineMarkupBuilder>()?;
    utils.add_class::<InlineUtilsUnit>()?;
    utils.add("Utils", py.get_type::<InlineUtilsUnit>())?;
    let manager = Py::new(py, InlineManager::default())?;
    utils.add(
        "generate_markup",
        manager.bind(py).getattr("generate_markup")?,
    )?;
    utils.add(
        "process_buttons",
        manager.bind(py).getattr("process_buttons")?,
    )?;
    utils.add(
        "sanitise_text",
        manager.bind(py).getattr("sanitise_text")?,
    )?;
    utils.add(
        "sanitize_text",
        manager.bind(py).getattr("sanitize_text")?,
    )?;
    utils.add(
        "build_pagination",
        manager.bind(py).getattr("build_pagination")?,
    )?;
    utils.add(
        "check_inline_security",
        manager.bind(py).getattr("check_inline_security")?,
    )?;
    let styles = pyo3::types::PySet::new(
        py,
        ["danger", "primary", "success"],
    )?;
    utils.add("VALID_BUTTON_STYLES", styles)?;
    utils.add("logger", logger_for(py, &format!("{top}.inline.utils"))?)?;

    // Unit submodules.
    let units: &[(&str, &str)] = &[
        ("form", "Form"),
        ("gallery", "Gallery"),
        ("list", "List"),
        ("query_gallery", "QueryGallery"),
        ("events", "Events"),
        ("bot_pm", "BotPM"),
        ("token_obtainment", "TokenObtainment"),
        ("guest", "Guest"),
        ("screens", "Screens"),
        ("manager", "InlineManager"),
    ];
    for (suffix, _class_name) in units {
        let module = deep_module(py, &format!("{top}.inline.{suffix}"))?;
        module.add_class::<InlineUnit>()?;
        module.add("logger", logger_for(py, &format!("{top}.inline.{suffix}"))?)?;
        match *suffix {
            "form" => {
                module.add_class::<InlineFormUnit>()?;
                module.add(
                    "Placeholder",
                    generic_named(state, py, "rcub_rust_compat.inline.form", "Placeholder")?,
                )?;
                module.add("VERIFICATION_EMOJIES", PyList::empty(py))?;
            }
            "gallery" => {
                module.add_class::<InlineGalleryUnit>()?;
                module.add(
                    "ListGalleryHelper",
                    generic_named(state, py, "rcub_rust_compat.inline.gallery", "ListGalleryHelper")?,
                )?;
            }
            "list" => {
                module.add_class::<InlineListUnit>()?;
            }
            "query_gallery" => {
                module.add_class::<InlineQueryGalleryUnit>()?;
            }
            "events" => {
                module.add_class::<InlineEventsUnit>()?;
            }
            "bot_pm" => {
                module.add_class::<InlineBotPmUnit>()?;
            }
            "token_obtainment" => {
                module.add_class::<InlineTokenUnit>()?;
                module.add("BOT_BASE_PATTERN", r"@\w+bot")?;
            }
            "guest" => {
                module.add_class::<InlineGuestUnit>()?;
            }
            "screens" => {
                module.add_class::<InlineScreensUnit>()?;
                module.add_class::<Screen>()?;
                module.add("COPY_LIMIT", 256)?;
                module.add("ROW_LIMIT", 8)?;
                module.add("KEYBOARD_LIMIT", 100)?;
                module.add(
                    "STYLES",
                    pyo3::types::PySet::new(
                        py,
                        ["primary", "success", "danger", "link"],
                    )?,
                )?;
            }
            "manager" => {
                module.add_class::<InlineManager>()?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn fill_pointers(module: &Bound<'_, PyModule>, state: &SharedDeep) -> PyResult<()> {
    let py = module.py();
    module.add_class::<PointerDict>()?;
    module.add_class::<PointerList>()?;
    module.add_class::<NestedPointerDict>()?;
    module.add_class::<NestedPointerList>()?;
    module.add_class::<BaseSerializingMiddlewareDict>()?;
    module.add_class::<BaseSerializingMiddlewareList>()?;
    module.add_class::<NamedTupleMiddlewareDict>()?;
    module.add_class::<NamedTupleMiddlewareList>()?;
    let _ = state;
    let _ = py;
    Ok(())
}

fn fill_database(
    py: Python<'_>,
    state: &SharedDeep,
    top: &str,
    ftg: bool,
) -> PyResult<()> {
    let database = deep_module(py, &format!("{top}.database"))?;
    database.setattr("__path__", PyList::empty(py))?;
    if ftg {
        database.add("Database", py.get_type::<FtgDatabase>())?;
        database.add("FTGDatabase", py.get_type::<FtgDatabase>())?;
        database.add_class::<NotifyingFuture>()?;
        database.add_class::<FtgCloudBackend>()?;
        database.add("CloudBackend", py.get_type::<FtgCloudBackend>())?;
        database.add_class::<FtgLocalBackend>()?;
        database.add("LocalBackend", py.get_type::<FtgLocalBackend>())?;
    } else {
        database.add_class::<Database>()?;
    }
    fill_pointers(&database, state)?;
    for error_name in ["NoAssetsChannel", "NoContentChannel"] {
        let class = cached_subclass(
            state,
            py,
            &format!("db:{error_name}"),
            error_name,
            &py.get_type::<pyo3::exceptions::PyException>().into_any(),
            "rcub_rust_compat.database",
            &[],
        )?;
        database.add(error_name, class)?;
    }
    database.add("logger", logger_for(py, &format!("{top}.database"))?)?;
    database.add(
        "flush_all",
        async_noop(py, py.None())?,
    )?;
    let pointers = deep_module(py, &format!("{top}.pointers"))?;
    fill_pointers(&pointers, state)?;
    pointers.add("logger", logger_for(py, &format!("{top}.pointers"))?)?;
    Ok(())
}

fn fill_log(py: Python<'_>, state: &SharedDeep, top: &str) -> PyResult<()> {
    let log = deep_module(py, &format!("{top}.log"))?;
    for error_name in [
        "HerokuException", "HikkaException", "ataraxiaException",
        "FTGException",
    ] {
        let class = cached_subclass(
            state,
            py,
            &format!("log:{error_name}"),
            error_name,
            &py.get_type::<pyo3::exceptions::PyException>().into_any(),
            "rcub_rust_compat.log",
            &[],
        )?;
        log.add(error_name, class)?;
    }
    log.add(
        "TelegramLogsHandler",
        generic_named(state, py, "rcub_rust_compat.log", "TelegramLogsHandler")?,
    )?;
    log.add("getlines", honest_raise(py, "log.getlines is not implemented in compat")?)?;
    log.add("override_text", async_noop(py, py.None())?)?;
    log.add("init", async_noop(py, py.None())?)?;
    log.add("old", py.None())?;
    log.add("COMMON_ERRORS", PyTuple::empty(py))?;
    log.add("INTERNET_ERRORS", PyTuple::empty(py))?;
    log.add("logger", logger_for(py, &format!("{top}.log"))?)?;
    Ok(())
}

fn fill_main_state(
    py: Python<'_>,
    top: &str,
    state_name: &str,
) -> PyResult<Py<PyAny>> {
    let main = deep_module(py, &format!("{top}.main"))?;
    let state = namespace(py)?;
    let asyncio = PyModule::import(py, "asyncio")?;
    let ready = asyncio.getattr("Event")?.call0()?;
    ready.call_method0("set")?;
    state.setattr("ready", ready)?;
    let arguments = namespace(py)?;
    arguments.setattr("port", 0)?;
    arguments.setattr("proxy_pass", false)?;
    state.setattr("arguments", &arguments)?;
    state.setattr("api_token", py.None())?;
    state.setattr("proxy", py.None())?;
    state.setattr("conn", py.None())?;
    let web = namespace(py)?;
    web.setattr("add_loader", async_noop(py, py.None())?)?;
    web.setattr("start_if_ready", async_noop(py, py.None())?)?;
    web.setattr("stop", async_noop(py, py.None())?)?;
    web.setattr("get_url", async_noop(py, py.None())?)?;
    state.setattr("web", &web)?;
    main.add(state_name, &state)?;
    main.add("ready", state.getattr("ready")?)?;
    main.add("web", &web)?;
    main.add("arguments", &arguments)?;
    main.add("api_token", py.None())?;
    main.add("proxy", py.None())?;
    main.add("conn", py.None())?;
    main.add("save_client_session", async_noop(py, py.None())?)?;
    main.add("__version__", "2.4.46")?;
    main.add("BASE_DIR", ".")?;
    Ok(state.unbind())
}

fn register_framework_trees(py: Python<'_>, state: &SharedDeep) -> PyResult<()> {
    // Shared state object for hikka/heroku main.
    let mut shared_main_state: Option<Py<PyAny>> = None;
    for top in ["hikka", "heroku", "rcub_modules"] {
        let pkg = deep_module(py, top)?;
        pkg.setattr("__path__", PyList::empty(py))?;
        fill_inline_tree(py, state, top)?;
        fill_database(py, state, top, false)?;
        fill_log(py, state, top)?;

        let libraries = deep_module(py, &format!("{top}.libraries"))?;
        libraries.setattr("__path__", PyList::empty(py))?;
        let strings = deep_module(py, &format!("{top}.strings"))?;
        strings.add_class::<Strings>()?;
        strings.add_class::<Translator>()?;

        // compat / geek
        let compat = deep_module(py, &format!("{top}.compat"))?;
        compat.setattr("__path__", PyList::empty(py))?;
        for suffix in ["compat.geek", "geek"] {
            let geek = deep_module(py, &format!("{top}.{suffix}"))?;
            geek.add_function(wrap_pyfunction!(geek_compat, &geek)?)?;
            geek.add("compat", geek.getattr("geek_compat")?)?;
            geek.add("geek_compat", geek.getattr("geek_compat")?)?;
        }
        let dragon = deep_module(py, &format!("{top}.compat.dragon"))?;
        attach_getattr(
            py,
            &dragon,
            state,
            "honest",
            &format!("{top}.compat.dragon"),
            "",
        )?;
        let pyroproxy = deep_module(py, &format!("{top}.compat.pyroproxy"))?;
        pyroproxy.add(
            "PyroProxyClient",
            generic_named(state, py, "rcub_rust_compat.compat.pyroproxy", "PyroProxyClient")?,
        )?;

        let dispatcher = deep_module(py, &format!("{top}.dispatcher"))?;
        dispatcher.add_class::<SecurityManager>()?;
        dispatcher.add("SecurityChecker", py.get_type::<SecurityManager>())?;
        let client = deep_module(py, &format!("{top}.client"))?;
        client.add(
            "CustomTelegramClient",
            generic_named(state, py, "rcub_rust_compat.client", "CustomTelegramClient")?,
        )?;
        client.add("TelegramClient", py.get_type::<TelegramClientStub>())?;

        let internal = deep_module(py, &format!("{top}._internal"))?;
        internal.add("fw_protect", async_noop(py, false.into_pyobject(py)?.to_owned().into_any().unbind())?)?;
        internal.add("restart", async_noop(py, false.into_pyobject(py)?.to_owned().into_any().unbind())?)?;
        internal.add("redact", honest_raise(py, "_internal.redact is not implemented in compat")?)?;
        internal.add("register_secret", async_noop(py, py.None())?)?;
        internal.add("register_secrets", async_noop(py, py.None())?)?;
        internal.add("private_write", honest_raise(py, "_internal.private_write is not implemented in compat")?)?;
        internal.add("validate_url", honest_raise(py, "_internal.validate_url is not implemented in compat")?)?;
        internal.add("fetch_text", honest_raise(py, "_internal.fetch_text needs the kernel network stack")?)?;
        internal.add("die", honest_raise(py, "_internal.die is not implemented in compat")?)?;
        internal.add("get_startup_callback", async_noop(py, py.None())?)?;
        internal.add("print_banner", async_noop(py, py.None())?)?;
        internal.add("logger", logger_for(py, &format!("{top}._internal"))?)?;

        let local_storage = deep_module(py, &format!("{top}._local_storage"))?;
        local_storage.add(
            "RemoteStorage",
            generic_named(state, py, "rcub_rust_compat._local_storage", "RemoteStorage")?,
        )?;
        local_storage.add(
            "LocalStorage",
            generic_named(state, py, "rcub_rust_compat._local_storage", "LocalStorage")?,
        )?;
        local_storage.add("MAX_FILESIZE", 20 * 1024 * 1024)?;
        local_storage.add("MAX_TOTALSIZE", 100 * 1024 * 1024)?;
        local_storage.add("logger", logger_for(py, &format!("{top}._local_storage"))?)?;

        let tl_cache = deep_module(py, &format!("{top}.tl_cache"))?;
        tl_cache.add(
            "CustomTelegramClient",
            generic_named(state, py, "rcub_rust_compat.client", "CustomTelegramClient")?,
        )?;
        tl_cache.add("hashable", honest_raise(py, "tl_cache.hashable is not implemented in compat")?)?;
        tl_cache.add("logger", logger_for(py, &format!("{top}.tl_cache"))?)?;
        tl_cache.add(
            "HerokuMessagePacker",
            generic_named(state, py, "rcub_rust_compat.tl_cache", "HerokuMessagePacker")?,
        )?;

        for suffix in ["web", "web.core"] {
            let web = deep_module(py, &format!("{top}.{suffix}"))?;
            let web_obj = namespace(py)?;
            web_obj.setattr("add_loader", async_noop(py, py.None())?)?;
            web_obj.setattr("start_if_ready", async_noop(py, py.None())?)?;
            web_obj.setattr("stop", async_noop(py, py.None())?)?;
            web_obj.setattr("get_url", async_noop(py, py.None())?)?;
            web.add("Web", &web_obj)?;
            web.add("logger", logger_for(py, &format!("{top}.{suffix}"))?)?;
        }
        let debugger = deep_module(py, &format!("{top}.web.debugger"))?;
        debugger.add(
            "WebDebugger",
            generic_named(state, py, "rcub_rust_compat.web.debugger", "WebDebugger")?,
        )?;

        // inline.tl (heroku)
        let inline_tl = deep_module(py, &format!("{top}.inline.tl"))?;
        inline_tl.add(
            "TelethonBot",
            generic_named(state, py, "rcub_rust_compat.inline.tl", "TelethonBot")?,
        )?;
        inline_tl.add("make_button", honest_raise(py, "inline.tl.make_button needs the kernel bot")?)?;
        inline_tl.add("web_document", honest_raise(py, "inline.tl.web_document needs the kernel bot")?)?;
        inline_tl.add("logger", logger_for(py, &format!("{top}.inline.tl"))?)?;

        // main / version / validators extras
        let state_obj = fill_main_state(py, top, top)?;
        if top != "rcub_modules" {
            match &shared_main_state {
                None => shared_main_state = Some(state_obj.clone_ref(py)),
                Some(shared) => {
                    let main = deep_module(py, &format!("{top}.main"))?;
                    main.add(top, shared.clone_ref(py))?;
                    main.add("hikka", shared.clone_ref(py))?;
                    main.add("heroku", shared.clone_ref(py))?;
                }
            }
            let main = deep_module(py, &format!("{top}.main"))?;
            main.add("SESSION_LOST_ERRORS", PyTuple::empty(py))?;
            main.add_function(wrap_pyfunction!(generate_random_long, &main)?)?;
            main.add(
                "generate_random_system_version",
                main.getattr("generate_random_long")?,
            )?;
            main.add("raise_auth", honest_raise(py, "main.raise_auth is not implemented in compat")?)?;
            main.add("run_config", honest_raise(py, "main.run_config is not implemented in compat")?)?;
        }
        let version = deep_module(py, &format!("{top}.version"))?;
        version.add("__version__", "2.4.46")?;
        version.add("version", "2.4.46")?;
        version.add("NO_GIT", true)?;
        version.add("check_branch", async_noop(py, py.None())?)?;
        let validators = deep_module(py, &format!("{top}.validators"))?;
        fill_validators(&validators)?;
        validators.add(
            "ALLOWED_EMOJIS",
            pyo3::types::PySet::empty(py)?,
        )?;
        let builtins = PyModule::import(py, "builtins")?;
        let config_types = PyTuple::new(
            py,
            [
                builtins.getattr("tuple")?,
                builtins.getattr("list")?,
                builtins.getattr("str")?,
                builtins.getattr("int")?,
                builtins.getattr("bool")?,
                py.None().bind(py).get_type().into_any(),
            ],
        )?;
        validators.add("ConfigAllowedTypes", config_types)?;
        let localized = cached_subclass(
            state,
            py,
            "validators:LocalizedText",
            "LocalizedText",
            &py.get_type::<pyo3::types::PyString>().into_any(),
            "rcub_rust_compat.validators",
            &[],
        )?;
        validators.add("LocalizedText", localized)?;

        // utils submodules / leak names
        for suffix in [
            "utils.args", "utils.entity", "utils.other",
            "utils.placeholders", "utils.messages", "utils.grep",
            "utils.rich", "utils.heroku",
        ] {
            let module = deep_module(py, &format!("{top}.{suffix}"))?;
            fill_utils(&module)?;
            module.add("parser", "html")?;
            module.add("logger", logger_for(py, &format!("{top}.{suffix}"))?)?;
            match suffix {
                "utils.args" => {
                    module.add("normalize_prefixes", honest_raise(py, "utils.args.normalize_prefixes is not implemented in compat")?)?;
                    module.add("format_prefixes", honest_raise(py, "utils.args.format_prefixes is not implemented in compat")?)?;
                    module.add("match_prefix", honest_raise(py, "utils.args.match_prefix is not implemented in compat")?)?;
                    module.add("user_prefixes", PyList::empty(py))?;
                }
                "utils.entity" => {
                    module.add("TAG_RE", py.None())?;
                    module.add("TELEGRAM_HTML_TAGS", PyTuple::empty(py))?;
                    module.add("is_private_asset_channel", async_noop(py, false.into_pyobject(py)?.to_owned().into_any().unbind())?)?;
                }
                "utils.other" => {
                    module.add("ALLOWED_IDS_CHANNEL", "heroku_white")?;
                    module.add("ALLOWED_IDS_MESSAGE", 4)?;
                    module.add("allowed_ids", PyList::empty(py))?;
                    module.add("custom_placeholders", PyDict::new(py))?;
                }
                "utils.placeholders" => {
                    module.add(
                        "LazyPlaceholderData",
                        generic_named(state, py, "rcub_rust_compat.utils.placeholders", "LazyPlaceholderData")?,
                    )?;
                    module.add("custom_placeholders", PyDict::new(py))?;
                }
                "utils.messages" => {
                    module.add("answer_with_media_fallback", honest_raise(py, "utils.messages.answer_with_media_fallback needs the kernel client")?)?;
                }
                "utils.grep" => {
                    module.add("filter_rich_lines", honest_raise(py, "utils.grep.filter_rich_lines is not implemented in compat")?)?;
                }
                "utils.rich" => {
                    module.add("install_rich_message_support", async_noop(py, py.None())?)?;
                }
                "utils.heroku" => {
                    module.add("version", "2.4.46")?;
                }
                _ => {}
            }
        }
        let event_filters = deep_module(py, &format!("{top}._event_filters"))?;
        event_filters.add(
            "find_failed_tag",
            honest_raise(py, "_event_filters.find_failed_tag is not implemented in compat")?,
        )?;
    }

    // FTG tree
    for top in ["friendly_telegram", "friendly-telegram", "ftg"] {
        let pkg = deep_module(py, top)?;
        pkg.setattr("__path__", PyList::empty(py))?;
        fill_inline_tree(py, state, top)?;
        fill_database(py, state, top, true)?;
        fill_log(py, state, top)?;
        let frontend = deep_module(py, &format!("{top}.database.frontend"))?;
        frontend.add("Database", py.get_type::<FtgDatabase>())?;
        frontend.add("FTGDatabase", py.get_type::<FtgDatabase>())?;
        frontend.add_class::<NotifyingFuture>()?;
        fill_pointers(&frontend, state)?;
        frontend.add("logger", logger_for(py, &format!("{top}.database.frontend"))?)?;
        let backend = deep_module(py, &format!("{top}.database.backend"))?;
        backend.add("CloudBackend", py.get_type::<FtgCloudBackend>())?;
        backend.add("logger", logger_for(py, &format!("{top}.database.backend"))?)?;
        let local_backend =
            deep_module(py, &format!("{top}.database.local_backend"))?;
        local_backend.add("LocalBackend", py.get_type::<FtgLocalBackend>())?;
        local_backend.add(
            "logger",
            logger_for(py, &format!("{top}.database.local_backend"))?,
        )?;
        for suffix in ["translations", "translations.core"] {
            let module = deep_module(py, &format!("{top}.{suffix}"))?;
            module.add_class::<Translator>()?;
            module.add("Translator", py.get_type::<Translator>())?;
            module.add("MAGIC", "ftg")?;
            module.add("logger", logger_for(py, &format!("{top}.{suffix}"))?)?;
        }
        let strings = deep_module(py, &format!("{top}.strings"))?;
        strings.add_class::<Strings>()?;
        for suffix in [
            "main", "version", "configurator", "heroku", "modules",
            "libraries",
        ] {
            let module = deep_module(py, &format!("{top}.{suffix}"))?;
            module.setattr("__path__", PyList::empty(py))?;
            module.add("__version__", "2.4.46")?;
            module.add("logger", logger_for(py, &format!("{top}.{suffix}"))?)?;
        }
        let compat = deep_module(py, &format!("{top}.compat"))?;
        compat.setattr("__path__", PyList::empty(py))?;
        for suffix in [
            "compat.dbhelper", "compat.util", "compat.uniborg",
            "compat.raphielgang",
        ] {
            let module = deep_module(py, &format!("{top}.{suffix}"))?;
            fill_utils(&module)?;
            module.add_class::<Database>()?;
            module.add("logger", logger_for(py, &format!("{top}.{suffix}"))?)?;
        }
        let allmodules = deep_module(py, &format!("{top}.allmodules"))?;
        allmodules.add_class::<AllModules>()?;
    }
    // rcub_modules FTG mirrors
    for suffix in [
        "database.frontend", "database.backend",
        "database.local_backend", "translations.core",
        "configurator", "heroku", "compat.dbhelper", "compat.util",
        "compat.uniborg", "compat.raphielgang",
    ] {
        let source = deep_module(py, &format!("friendly_telegram.{suffix}"))?;
        let modules = sys_modules(py)?;
        modules.set_item(format!("rcub_modules.{suffix}"), &source)?;
    }
    Ok(())
}

fn register_mcub_tree(py: Python<'_>, state: &SharedDeep) -> PyResult<()> {
    let loader = deep_module(py, "rcub_modules.loader")?;
    for (suffix, class_name) in [
        ("core.lib.loader.decorators", ""),
        ("core.lib.loader.base", "ModuleBase"),
        ("core.lib.loader.register", "Register"),
        ("core.lib.loader.security", ""),
        ("core.lib.loader.kernel_proxy", ""),
        ("core.lib.loader.inline", ""),
    ] {
        let module = deep_module(py, suffix)?;
        fill_loader(&module)?;
        if class_name == "ModuleBase" {
            module.add("ModuleBase", py.get_type::<Module>())?;
        }
        if class_name == "Register" {
            module.add_class::<Register>()?;
        }
    }
    // hikka_compat package mirrors hikka surfaces
    let hikka_compat = deep_module(py, "core.lib.loader.hikka_compat")?;
    hikka_compat.setattr("__path__", PyList::empty(py))?;
    for suffix in ["validators", "loader", "utils", "security"] {
        let source = deep_module(py, &format!("hikka.{suffix}"))?;
        let modules = sys_modules(py)?;
        modules.set_item(
            format!("core.lib.loader.hikka_compat.{suffix}"),
            &source,
        )?;
        hikka_compat.add(suffix, &source)?;
    }
    let core_types = deep_module(py, "core.lib.types")?;
    core_types.setattr("__path__", PyList::empty(py))?;
    core_types.add("Event", generic_named(state, py, "core.lib.types", "Event")?)?;
    core_types.add("Message", state.type_class(py, "Message")?)?;
    for suffix in ["event", "message", "kernel", "client", "register"] {
        let module = deep_module(py, &format!("core.lib.types.{suffix}"))?;
        module.add("Event", generic_named(state, py, "core.lib.types", "Event")?)?;
        module.add("Message", state.type_class(py, "Message")?)?;
        module.add_class::<Register>()?;
    }
    let inline_message = deep_module(py, "core.lib.types.inline_message")?;
    inline_message.add_class::<InlineMessage>()?;
    let rich_buttons = deep_module(py, "core.lib.rich_buttons")?;
    rich_buttons.add_class::<InlineMarkupBuilder>()?;
    rich_buttons.add_class::<Button>()?;
    let core_utils = deep_module(py, "core.lib.utils")?;
    core_utils.setattr("__path__", PyList::empty(py))?;
    fill_utils(&core_utils)?;
    let exceptions = deep_module(py, "core.lib.utils.exceptions")?;
    exceptions.add("LoadError", py.get_type::<LoadError>())?;
    exceptions.add("SelfUnload", py.get_type::<SelfUnload>())?;
    for suffix in [
        "core.lib.time", "core.lib.time.cache", "core.lib.base",
        "core.lib.mixin",
    ] {
        let module = deep_module(py, suffix)?;
        module.setattr("__path__", PyList::empty(py))?;
        module.add("logger", logger_for(py, suffix)?)?;
    }
    let cache = deep_module(py, "core.lib.time.cache")?;
    cache.add(
        "TTLCache",
        generic_named(state, py, "core.lib.time.cache", "TTLCache")?,
    )?;
    let scheduler = deep_module(py, "core.lib.time.scheduler")?;
    attach_getattr(py, &scheduler, state, "honest", "core.lib.time.scheduler", "")?;
    let version = deep_module(py, "core.version")?;
    version.add("__version__", "2.4.46")?;
    version.add("version", "2.4.46")?;
    let kernel = deep_module(py, "core.kernel")?;
    kernel.add("Kernel", generic_named(state, py, "core.kernel", "Kernel")?)?;
    let tetko = deep_module(py, "core.tetko")?;
    attach_getattr(py, &tetko, state, "honest", "core.tetko", "")?;
    let core_inline_bot = deep_module(py, "core_inline.bot")?;
    core_inline_bot.add(
        "InlineBot",
        generic_named(state, py, "core_inline.bot", "InlineBot")?,
    )?;
    let loaded = deep_module(py, "rcub_modules.loaded")?;
    loaded.setattr("__path__", PyList::empty(py))?;
    let libraries = deep_module(py, "rcub_modules.libraries")?;
    libraries.setattr("__path__", PyList::empty(py))?;
    let _ = loader;
    Ok(())
}

fn register_ataraxia_tree(py: Python<'_>, state: &SharedDeep) -> PyResult<()> {
    let top = "ataraxia";
    let pkg = deep_module(py, top)?;
    pkg.setattr("__path__", PyList::empty(py))?;
    fill_inline_tree(py, state, top)?;
    fill_database(py, state, top, false)?;
    fill_log(py, state, top)?;
    let database = deep_module(py, "ataraxia.database")?;
    database.add("db", Py::new(py, Database::default())?)?;
    let client = deep_module(py, "ataraxia.client")?;
    client.add(
        "CustomTelegramClient",
        generic_named(state, py, "rcub_rust_compat.client", "CustomTelegramClient")?,
    )?;
    client.add("Record", generic_named(state, py, "ataraxia.client", "Record")?)?;
    client.add("CACHE_MAX_AGE", 3600)?;
    client.add("CACHE_PURGE_INTERVAL", 300)?;
    client.add("client", py.None())?;
    let dispatcher = deep_module(py, "ataraxia.dispatcher")?;
    dispatcher.add(
        "CommandDispatcher",
        generic_named(state, py, "ataraxia.dispatcher", "CommandDispatcher")?,
    )?;
    let types = deep_module(py, "ataraxia.types")?;
    fill_types(&types)?;
    types.add_class::<Screen>()?;
    types.add("get_guest_handlers", async_noop(py, PyList::empty(py).into_any().unbind())?)?;
    // inline extras
    let inline_bot = deep_module(py, "ataraxia.inline.bot")?;
    inline_bot.add_class::<InlineBotProxy>()?;
    inline_bot.add("InlineBot", py.get_type::<InlineBotProxy>())?;
    inline_bot.add("DEFAULT", py.None())?;
    let botapi = deep_module(py, "ataraxia.inline.botapi")?;
    for name in ["BotApi", "InlineKeyboardMarkup", "InlineKeyboardButton"] {
        botapi.add(name, generic_named(state, py, "ataraxia.inline.botapi", name)?)?;
    }
    for suffix in ["inline.convert", "inline.errors"] {
        let module = deep_module(py, &format!("ataraxia.{suffix}"))?;
        module.add("logger", logger_for(py, &format!("ataraxia.{suffix}"))?)?;
    }
    let inline_utils = deep_module(py, "ataraxia.inline.utils")?;
    inline_utils.add(
        "VALID_BUTTON_STYLES",
        pyo3::types::PySet::new(py, ["danger", "primary", "success", "link"])?,
    )?;
    inline_utils.add(
        "MEDIA_KEYS",
        PyTuple::new(py, ["photo", "gif", "video", "file", "location", "audio"])?,
    )?;
    // utils submodules
    for suffix in [
        "utils.args", "utils.ataraxia", "utils.entity", "utils.git",
        "utils.messages", "utils.network", "utils.other",
        "utils.output", "utils.placeholders", "utils.platform",
    ] {
        let module = deep_module(py, &format!("ataraxia.{suffix}"))?;
        fill_utils(&module)?;
        module.add("logger", logger_for(py, &format!("ataraxia.{suffix}"))?)?;
        match suffix {
            "utils.args" => {
                for name in ["iter_attrs", "validate_html", "get_kwargs", "get_args_int", "get_args_bool"] {
                    module.add(name, honest_raise(py, &format!("ataraxia.{suffix}.{name} is not implemented in compat"))?)?;
                }
            }
            "utils.ataraxia" => {
                module.add("version", "Ethene")?;
                module.add("get_version_raw", async_noop(py, "Ethene".into_pyobject(py)?.to_owned().into_any().unbind())?)?;
                module.add("get_base_dir", async_noop(py, ".".into_pyobject(py)?.to_owned().into_any().unbind())?)?;
                module.add("get_dir", async_noop(py, ".".into_pyobject(py)?.to_owned().into_any().unbind())?)?;
            }
            "utils.git" => {
                for name in ["get_git_info", "get_git_hash", "get_commit_url", "get_git_status", "get_last_commit_message", "get_commit_count", "is_up_to_date"] {
                    module.add(name, honest_raise(py, &format!("ataraxia.utils.git.{name} needs a git checkout"))?)?;
                }
            }
            "utils.messages" => {
                for name in ["get_topic", "mime_type", "get_message_link", "array_sum", "answer_file", "is_serializable", "extract_urls", "has_media"] {
                    module.add(name, honest_raise(py, &format!("ataraxia.utils.messages.{name} is not implemented in compat"))?)?;
                }
            }
            "utils.other" => {
                for name in ["rand", "invite_inline_bot", "run_sync", "run_async", "merge", "chunks", "atexit", "format_file_size", "is_url", "get_iso_time", "safe_getattr", "duration"] {
                    module.add(name, honest_raise(py, &format!("ataraxia.utils.other.{name} is not implemented in compat"))?)?;
                }
            }
            "utils.output" => {
                module.add("escape", module.getattr("escape_html")?)?;
            }
            "utils.platform" => {
                module.add("get_named_platform", async_noop(py, "rcub".into_pyobject(py)?.to_owned().into_any().unbind())?)?;
                module.add("get_platform_emoji", async_noop(py, "⛈️".into_pyobject(py)?.to_owned().into_any().unbind())?)?;
                module.add("get_ram_usage", honest_raise(py, "get_ram_usage is not implemented in compat")?)?;
                module.add("get_cpu_usage", honest_raise(py, "get_cpu_usage is not implemented in compat")?)?;
            }
            _ => {}
        }
    }
    let libraries = deep_module(py, "ataraxia.libraries")?;
    libraries.setattr("__path__", PyList::empty(py))?;
    let version = deep_module(py, "ataraxia.version")?;
    version.add("__version__", "Ethene")?;
    version.add("version", "Ethene")?;
    version.add("legacy_version", "Rise")?;
    version.add("branch", "main")?;
    version.add("commit", "unknown")?;
    version.add("commit_full", "")?;
    version.add("get_branch", async_noop(py, "main".into_pyobject(py)?.to_owned().into_any().unbind())?)?;
    let main = deep_module(py, "ataraxia.main")?;
    main.add("BASE_DIR", ".")?;
    main.add("BASE_PATH", ".")?;
    main.add("CONFIG_PATH", ".")?;
    main.add("LATIN_MOCK", PyDict::new(py))?;
    main.add("__version__", "Ethene")?;
    let main_state = namespace(py)?;
    let asyncio = PyModule::import(py, "asyncio")?;
    let ready = asyncio.getattr("Event")?.call0()?;
    ready.call_method0("set")?;
    main_state.setattr("ready", ready)?;
    main.add("state", &main_state)?;
    // _cache / _reference_finder leak names
    let cache = deep_module(py, "ataraxia._cache")?;
    cache.add("ROOT", ".")?;
    cache.add("KEEP", 30 * 24 * 3600)?;
    cache.add("read", honest_raise(py, "_cache.read is not implemented in compat")?)?;
    cache.add("write", honest_raise(py, "_cache.write is not implemented in compat")?)?;
    let pathlib = PyModule::import(py, "pathlib")?;
    cache.add("Path", pathlib.getattr("Path")?)?;
    let modules = sys_modules(py)?;
    modules.set_item("rcub_modules._cache", &cache)?;
    let finder = deep_module(py, "ataraxia._reference_finder")?;
    finder.add(
        "replace_all_refs",
        honest_raise(py, "_reference_finder.replace_all_refs is not implemented in compat")?,
    )?;
    finder.add("proxy0", py.None())?;
    finder.add("logger", logger_for(py, "ataraxia._reference_finder")?)?;
    modules.set_item("rcub_modules._reference_finder", &finder)?;
    // rcub_modules mirrors
    for suffix in [
        "client", "inline.screens", "inline.manager", "inline.bot",
        "inline.botapi", "inline.convert", "inline.errors",
        "inline.guest", "inline.core",
    ] {
        let source = deep_module(py, &format!("ataraxia.{suffix}"))?;
        modules.set_item(format!("rcub_modules.{suffix}"), &source)?;
    }
    Ok(())
}

/// Ethene decorator object: validates async handlers, tags the
/// function for dispatch and attaches an EtheneSpec.
#[pyclass(module = "rcub_rust_compat")]
pub struct EtheneDecorator {
    pub kind: String,
    pub name: Option<String>,
    pub aliases: Vec<String>,
    pub access: Vec<String>,
    pub dangerous: bool,
    pub filter: Option<Py<PyAny>>,
    pub prefix: Option<String>,
    pub event: Option<String>,
    pub updates: Option<Py<PyAny>>,
}

#[pymethods]
impl EtheneDecorator {
    fn __call__(&self, py: Python<'_>, func: Py<PyAny>) -> PyResult<Py<PyAny>> {
        let bound = func.bind(py);
        let inspect = PyModule::import(py, "inspect")?;
        if !inspect
            .getattr("iscoroutinefunction")?
            .call1((bound,))?
            .is_truthy()?
        {
            return Err(PyTypeError::new_err(format!(
                "@{} is for methods with `async def`",
                self.kind
            )));
        }
        let func_name: String = bound
            .getattr("__name__")
            .and_then(|n| n.extract())
            .unwrap_or_default();
        let name = self.name.clone().unwrap_or_else(|| func_name.clone());
        let doc: String = inspect
            .getattr("getdoc")?
            .call1((bound,))?
            .extract::<Option<String>>()?
            .unwrap_or_default();
        let spec = Py::new(
            py,
            EtheneSpec {
                kind: self.kind.clone(),
                name: name.clone(),
                aliases: self.aliases.clone(),
                access: self.access.clone(),
                dangerous: self.dangerous,
                filter: self.filter.as_ref().map(|f| f.clone_ref(py)),
                doc,
                prefix: self.prefix.clone(),
                event: self.event.clone(),
                updates: self.updates.as_ref().map(|u| u.clone_ref(py)),
            },
        )?;
        let tagged = tag_function(py, &self.kind, Some(&name), func)?;
        let tagged_bound = tagged.bind(py);
        tagged_bound.setattr("__ethene_spec__", &spec)?;
        tagged_bound.setattr("__ataraxia_specs__", PyTuple::new(py, [&spec])?)?;
        match self.kind.as_str() {
            "command" => {
                tagged_bound.setattr("is_command", true)?;
                tagged_bound.setattr("__explicit_name__", &name)?;
                tagged_bound.setattr("alias", PyList::new(py, &self.aliases)?)?;
                tagged_bound.setattr("security", 0)?;
            }
            "watcher" => {
                tagged_bound.setattr("is_watcher", true)?;
            }
            "raw" => {
                tagged_bound.setattr("is_raw_handler", true)?;
                if let Some(updates) = &self.updates {
                    tagged_bound.setattr("updates", updates.clone_ref(py))?;
                }
            }
            "inline_query" => {
                tagged_bound.setattr("is_inline_handler", true)?;
                tagged_bound.setattr("__explicit_name__", &name)?;
                tagged_bound.setattr("security", 0)?;
            }
            "guest_command" => {
                let guest = PyList::empty(py);
                let entry = PyDict::new(py);
                entry.set_item("doc", "")?;
                guest.append(PyTuple::new(
                    py,
                    [
                        name.clone().into_pyobject(py)?.to_owned().into_any(),
                        entry.into_any(),
                    ],
                )?)?;
                tagged_bound.setattr("_mcub_guest_commands", guest)?;
            }
            "callback" => {
                tagged_bound.setattr("is_callback_handler", true)?;
                let prefix = self.prefix.clone().unwrap_or_default();
                tagged_bound.setattr("pattern", format!("{prefix}:"))?;
                tagged_bound.setattr("security", 0)?;
            }
            "bot_event" => {
                tagged_bound.setattr("is_bot_update_handler", true)?;
                let event = self.event.clone().unwrap_or_else(|| "message".into());
                let types = if event == "*" || event == "message" {
                    PyList::empty(py)
                } else {
                    PyList::new(py, [event])?
                };
                tagged_bound.setattr("bot_update_types", types)?;
            }
            "placeholder" => {
                tagged_bound.setattr("__ethene_placeholder__", &name)?;
            }
            _ => {}
        }
        Ok(tagged)
    }
}

fn ethene_word(value: &str) -> PyResult<String> {
    if value.split_whitespace().count() != 1
        || value.contains('.')
        || value.contains('@')
        || value.is_empty()
    {
        return Err(PyTypeError::new_err(format!(
            "{value:?} is a bad name: it's one word without dots and @"
        )));
    }
    Ok(value.to_ascii_lowercase())
}

fn ethene_roles(access: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let mut out = Vec::new();
    let Some(access) = access else {
        return Ok(out);
    };
    if access.is_none() {
        return Ok(out);
    }
    if access.is_instance_of::<pyo3::types::PyString>()
        || access.is_instance_of::<Role>()
    {
        return Err(PyTypeError::new_err("access is a list of Role"));
    }
    for role in access.try_iter()? {
        let role = role?;
        let text = if let Ok(role) = role.extract::<PyRef<'_, Role>>() {
            role.value.clone()
        } else {
            role.extract::<String>().map_err(|_| {
                PyTypeError::new_err("access is a list of Role")
            })?
        };
        if Role::from_value(&text).is_none() {
            return Err(PyTypeError::new_err(format!(
                "access is a list of Role: {text:?}"
            )));
        }
        if !out.contains(&text) {
            out.push(text);
        }
    }
    Ok(out)
}

macro_rules! ethene_named_decorator {
    ($fn_name:ident, $kind:literal) => {
        #[pyfunction]
        #[pyo3(signature = (name=None, *args, **kwargs))]
        fn $fn_name(
            py: Python<'_>,
            name: Option<Py<PyAny>>,
            args: &Bound<'_, PyTuple>,
            kwargs: Option<&Bound<'_, PyDict>>,
        ) -> PyResult<Py<PyAny>> {
            let _ = args;
            if let Some(name) = &name {
                if name.bind(py).is_callable()
                    && !name.bind(py).is_instance_of::<pyo3::types::PyString>()
                {
                    return Err(PyTypeError::new_err(format!(
                        "@{} is written with brackets: @{}(…)",
                        $kind, $kind
                    )));
                }
            }
            let word = match &name {
                Some(name) => Some(ethene_word(&name.bind(py).extract::<String>()?)?),
                None => None,
            };
            let kw = |key: &str| -> Option<Py<PyAny>> {
                kwargs
                    .and_then(|k| k.get_item(key).ok().flatten())
                    .map(|v| v.unbind())
            };
            let mut aliases = Vec::new();
            if let Some(raw) = kw("aliases") {
                let bound = raw.bind(py);
                if bound.is_instance_of::<pyo3::types::PyString>() {
                    return Err(PyTypeError::new_err("aliases is a list"));
                }
                for alias in bound.try_iter()? {
                    let alias = ethene_word(&alias?.extract::<String>()?)?;
                    if Some(&alias) != word.as_ref() && !aliases.contains(&alias) {
                        aliases.push(alias);
                    }
                }
            }
            let access_value = kw("access");
            let access = ethene_roles(
                access_value.as_ref().map(|v| v.bind(py)).as_ref().map(|b| *b),
            )?;
            let dangerous = kw("dangerous")
                .map(|v| v.bind(py).is_truthy().unwrap_or(false))
                .unwrap_or(false);
            let filter = kw("filter");
            if let Some(filter) = &filter {
                if !filter.bind(py).is_none()
                    && !filter.bind(py).is_instance_of::<Filter>()
                {
                    return Err(PyTypeError::new_err(format!(
                        "@{}(…) takes a Filter",
                        $kind
                    )));
                }
            }
            Ok(Py::new(
                py,
                EtheneDecorator {
                    kind: $kind.to_string(),
                    name: word,
                    aliases,
                    access,
                    dangerous,
                    filter,
                    prefix: None,
                    event: None,
                    updates: None,
                },
            )?
            .into_any())
        }
    };
}
ethene_named_decorator!(ethene_command, "command");
ethene_named_decorator!(ethene_inline_query, "inline_query");
ethene_named_decorator!(ethene_guest_command, "guest_command");
ethene_named_decorator!(ethene_placeholder, "placeholder");

#[pyfunction]
#[pyo3(signature = (filter=None))]
fn ethene_watcher(py: Python<'_>, filter: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    if let Some(filter) = &filter {
        if !filter.bind(py).is_none() && !filter.bind(py).is_instance_of::<Filter>() {
            return Err(PyTypeError::new_err("@watcher(…) takes a Filter"));
        }
    }
    Ok(Py::new(
        py,
        EtheneDecorator {
            kind: "watcher".into(),
            name: None,
            aliases: Vec::new(),
            access: Vec::new(),
            dangerous: false,
            filter,
            prefix: None,
            event: None,
            updates: None,
        },
    )?
    .into_any())
}

#[pyfunction]
#[pyo3(signature = (*updates))]
fn ethene_raw(py: Python<'_>, updates: &Bound<'_, PyTuple>) -> PyResult<Py<PyAny>> {
    if updates.is_empty()
        || !updates
            .iter()
            .all(|u| u.is_instance_of::<pyo3::types::PyType>())
    {
        return Err(PyTypeError::new_err(
            "Types of updates are needed: @raw(UpdateUserTyping, …)",
        ));
    }
    Ok(Py::new(
        py,
        EtheneDecorator {
            kind: "raw".into(),
            name: None,
            aliases: Vec::new(),
            access: Vec::new(),
            dangerous: false,
            filter: None,
            prefix: None,
            event: None,
            updates: Some(updates.clone().unbind().into_any()),
        },
    )?
    .into_any())
}

#[pyfunction]
fn ethene_callback(py: Python<'_>, prefix: Py<PyAny>) -> PyResult<Py<PyAny>> {
    let prefix = prefix.bind(py).extract::<String>().map_err(|_| {
        PyTypeError::new_err("bad prefix: it's what stands before `:` in the data")
    })?;
    if prefix.is_empty() || prefix.contains(':') {
        return Err(PyTypeError::new_err(format!(
            "{prefix:?} is a bad prefix: it's what stands before `:` in the data"
        )));
    }
    Ok(Py::new(
        py,
        EtheneDecorator {
            kind: "callback".into(),
            name: None,
            aliases: Vec::new(),
            access: Vec::new(),
            dangerous: false,
            filter: None,
            prefix: Some(prefix),
            event: None,
            updates: None,
        },
    )?
    .into_any())
}

#[pyfunction]
#[pyo3(signature = (event=None))]
fn ethene_bot_event(py: Python<'_>, event: Option<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    let event = match event {
        None => "message".to_string(),
        Some(event) => event.bind(py).extract::<String>().map_err(|_| {
            PyTypeError::new_err("not a name of an event")
        })?,
    };
    if event.is_empty() {
        return Err(PyTypeError::new_err("not a name of an event"));
    }
    Ok(Py::new(
        py,
        EtheneDecorator {
            kind: "bot_event".into(),
            name: None,
            aliases: Vec::new(),
            access: Vec::new(),
            dangerous: false,
            filter: None,
            prefix: None,
            event: Some(event),
            updates: None,
        },
    )?
    .into_any())
}

fn register_ethene(py: Python<'_>, state: &SharedDeep) -> PyResult<()> {
    let api = deep_module(py, "ataraxia.api")?;
    api.add("Module", py.get_type::<Module>())?;
    api.add("Config", py.get_type::<ModuleConfig>())?;
    api.add("Option", py.get_type::<ConfigValue>())?;
    api.add_class::<Role>()?;
    api.add("LoadError", py.get_type::<LoadError>())?;
    api.add("Suspend", py.get_type::<Suspend>())?;
    api.add_function(wrap_pyfunction!(ethene_command, &api)?)?;
    api.add("command", api.getattr("ethene_command")?)?;
    api.add_function(wrap_pyfunction!(ethene_watcher, &api)?)?;
    api.add("watcher", api.getattr("ethene_watcher")?)?;
    api.add_function(wrap_pyfunction!(ethene_raw, &api)?)?;
    api.add("raw", api.getattr("ethene_raw")?)?;
    api.add_function(wrap_pyfunction!(ethene_inline_query, &api)?)?;
    api.add("inline_query", api.getattr("ethene_inline_query")?)?;
    api.add_function(wrap_pyfunction!(ethene_guest_command, &api)?)?;
    api.add("guest_command", api.getattr("ethene_guest_command")?)?;
    api.add_function(wrap_pyfunction!(ethene_callback, &api)?)?;
    api.add("callback", api.getattr("ethene_callback")?)?;
    api.add_function(wrap_pyfunction!(ethene_bot_event, &api)?)?;
    api.add("bot_event", api.getattr("ethene_bot_event")?)?;
    api.add_function(wrap_pyfunction!(ethene_placeholder, &api)?)?;
    api.add("placeholder", api.getattr("ethene_placeholder")?)?;
    api.add_class::<EtheneLoop>()?;
    api.add("loop", py.get_type::<EtheneLoop>())?;
    api.add("filters", Py::new(py, Filters)?)?;
    // emoji namespace
    let emoji_ns = namespace(py)?;
    emoji_ns.setattr("Emoji", py.get_type::<EtheneEmoji>())?;
    for (name, id, char_) in ETHENE_EMOJI_TABLE {
        emoji_ns.setattr(
            *name,
            Py::new(
                py,
                EtheneEmoji {
                    id: id.to_string(),
                    char_: char_.to_string(),
                },
            )?,
        )?;
    }
    for (alias, target) in ETHENE_EMOJI_ALIASES {
        emoji_ns.setattr(*alias, emoji_ns.getattr(*target)?)?;
    }
    let platform_logo = PyTuple::new(
        py,
        [
            emoji_ns.getattr("logo_1")?,
            emoji_ns.getattr("logo_2")?,
            emoji_ns.getattr("logo_3")?,
            emoji_ns.getattr("logo_4")?,
        ],
    )?;
    emoji_ns.setattr("platform_logo", &platform_logo)?;
    emoji_ns.setattr("logo", &platform_logo)?;
    let emoji_mod = deep_module(py, "ataraxia.emoji")?;
    emoji_mod.add_class::<EtheneEmoji>()?;
    emoji_mod.add("Emoji", py.get_type::<EtheneEmoji>())?;
    for (name, _, _) in ETHENE_EMOJI_TABLE {
        emoji_mod.add(*name, emoji_ns.getattr(*name)?)?;
    }
    for (alias, _) in ETHENE_EMOJI_ALIASES {
        emoji_mod.add(*alias, emoji_ns.getattr(*alias)?)?;
    }
    emoji_mod.add("platform_logo", &platform_logo)?;
    emoji_mod.add("logo", &platform_logo)?;
    emoji_mod.add_function(wrap_pyfunction!(emoji_render_text, &emoji_mod)?)?;
    emoji_mod.add("render_text", emoji_mod.getattr("emoji_render_text")?)?;
    emoji_mod.add_function(wrap_pyfunction!(emoji_plain, &emoji_mod)?)?;
    emoji_mod.add("plain", emoji_mod.getattr("emoji_plain")?)?;
    emoji_ns.setattr("render_text", emoji_mod.getattr("render_text")?)?;
    emoji_ns.setattr("plain", emoji_mod.getattr("plain")?)?;
    api.add("emoji", &emoji_ns)?;
    let utils = deep_module(py, "ataraxia.api.utils")?;
    fill_utils(&utils)?;
    api.add("utils", &utils)?;
    let validators = deep_module(py, "ataraxia.api.validators")?;
    fill_validators(&validators)?;
    api.add("validators", &validators)?;
    api.setattr(
        "__all__",
        PyList::new(
            py,
            [
                "Config", "LoadError", "Module", "Option", "Role",
                "Suspend", "bot_event", "callback", "command", "emoji",
                "filters", "guest_command", "inline_query", "loop",
                "placeholder", "raw", "utils", "validators", "watcher",
            ],
        )?,
    )?;

    // runtime tree
    let runtime = deep_module(py, "ataraxia.runtime")?;
    runtime.setattr("__path__", PyList::empty(py))?;
    let specs = deep_module(py, "ataraxia.runtime.specs")?;
    specs.add_class::<Role>()?;
    specs.add_class::<EtheneSpec>()?;
    specs.add("Spec", py.get_type::<EtheneSpec>())?;
    for name in [
        "command", "watcher", "raw", "inline_query", "guest_command",
        "callback", "bot_event", "placeholder",
    ] {
        specs.add(name, api.getattr(name)?)?;
    }
    let runtime_filters = deep_module(py, "ataraxia.runtime.filters")?;
    runtime_filters.add_class::<Filter>()?;
    let filters_obj = Py::new(py, Filters)?;
    for name in ETHENE_FILTER_NAMES {
        runtime_filters.add(*name, filters_obj.bind(py).getattr(*name)?)?;
    }
    for name in ["chat", "user", "regex"] {
        runtime_filters.add(name, filters_obj.bind(py).getattr(name)?)?;
    }
    let runtime_config = deep_module(py, "ataraxia.runtime.config")?;
    runtime_config.add("Config", py.get_type::<ModuleConfig>())?;
    runtime_config.add("Option", py.get_type::<ConfigValue>())?;
    let runtime_module = deep_module(py, "ataraxia.runtime.module")?;
    runtime_module.add("Module", py.get_type::<Module>())?;
    runtime_module.add("LoadError", py.get_type::<LoadError>())?;
    runtime_module.add("Suspend", py.get_type::<Suspend>())?;
    runtime_module.add_class::<EtheneLoop>()?;
    runtime_module.add("loop", py.get_type::<EtheneLoop>())?;
    runtime_module.add_class::<EtheneSection>()?;
    runtime_module.add("Section", py.get_type::<EtheneSection>())?;
    runtime_module.add_class::<EtheneModules>()?;
    runtime_module.add("Modules", py.get_type::<EtheneModules>())?;
    let runtime_guard = deep_module(py, "ataraxia.runtime.guard")?;
    runtime_guard.add_class::<Guard>()?;
    runtime_guard.add_class::<Grant>()?;
    runtime_guard.add_class::<Place>()?;
    let runtime_context = deep_module(py, "ataraxia.runtime.context")?;
    runtime_context.add_class::<EtheneAccount>()?;
    runtime_context.add("Account", py.get_type::<EtheneAccount>())?;
    let runtime_source = deep_module(py, "ataraxia.runtime.source")?;
    runtime_source.add_class::<EtheneMeta>()?;
    runtime_source.add("Meta", py.get_type::<EtheneMeta>())?;
    runtime_source.add("SourceError", py.get_type::<SourceError>())?;
    runtime_source.add_function(wrap_pyfunction!(atx_read, &runtime_source)?)?;
    runtime_source.add_function(wrap_pyfunction!(atx_pack, &runtime_source)?)?;
    runtime_source.add_function(wrap_pyfunction!(atx_hash, &runtime_source)?)?;
    runtime_source.add("API", ATX_API)?;
    runtime_source.add("MAX_ARCHIVE", ATX_MAX_ARCHIVE)?;
    let pack = deep_module(py, "ataraxia.pack")?;
    pack.add_function(wrap_pyfunction!(atx_read, &pack)?)?;
    pack.add_function(wrap_pyfunction!(atx_pack, &pack)?)?;
    pack.add_function(wrap_pyfunction!(atx_install, &pack)?)?;
    pack.add_function(wrap_pyfunction!(atx_hash, &pack)?)?;
    pack.add("SourceError", py.get_type::<SourceError>())?;
    pack.add("Meta", py.get_type::<EtheneMeta>())?;
    pack.add("API", ATX_API)?;
    let ataraxia = deep_module(py, "ataraxia")?;
    ataraxia.add("api", &api)?;
    ataraxia.add("emoji", &emoji_mod)?;
    ataraxia.add("runtime", &runtime)?;
    ataraxia.add("pack", &pack)?;
    ataraxia.add("__version__", "Ethene")?;
    let _ = state;
    Ok(())
}

pub fn register_deep(py: Python<'_>) -> PyResult<()> {
    let state: SharedDeep = Arc::new(DeepState {
        registry: parse_tl_registry(),
        cache: Mutex::new(ClassCache::default()),
    });
    // Pointer dunders from named descriptors.
    set_dunder_from(
        py,
        &py.get_type::<PointerDict>().into_any(),
        "__ior__",
        "ior",
    );
    set_dunder_from(
        py,
        &py.get_type::<PointerList>().into_any(),
        "__iadd__",
        "iadd",
    );
    set_dunder_from(
        py,
        &py.get_type::<PointerList>().into_any(),
        "__imul__",
        "imul",
    );
    register_telethon(py, &state)?;
    register_framework_trees(py, &state)?;
    register_mcub_tree(py, &state)?;
    register_ataraxia_tree(py, &state)?;
    register_ethene(py, &state)?;
    for top in [
        "hikka", "heroku", "rcub_modules", "friendly_telegram",
        "friendly-telegram", "ftg", "ataraxia",
    ] {
        let translations = deep_module(py, &format!("{top}.translations"))?;
        translations.add_class::<Translator>()?;
        translations.add_class::<Strings>()?;
        translations.add(
            "SUPPORTED_LANGUAGES",
            PyList::new(py, ["en", "ru", "uk", "de", "es"])?,
        )?;
        translations.add("logger", logger_for(py, &format!("{top}.translations"))?)?;
    }
    // Stub finder last, once known trees exist in sys.modules.
    let sys = PyModule::import(py, "sys")?;
    let meta_path = sys.getattr("meta_path")?;
    let finder = Py::new(
        py,
        StubFinder {
            state: state.clone(),
        },
    )?;
    meta_path.call_method1("insert", (0, finder))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_message(py: Python<'_>, text: &str) -> Py<PyAny> {
        let code = std::ffi::CString::new(
            r#"
class FakeMessage:
    def __init__(self, text):
        self.raw_text = text
        self.text = text
        self.outgoing = True
        self.chat_id = 123
        self.sender_id = 42
        self.edits = []
        self.replies = []
    async def edit(self, text, **kwargs):
        self.edits.append(text)
        return self
    async def reply(self, text, **kwargs):
        self.replies.append(text)
        return self
    async def get_reply_message(self):
        return None
    async def delete(self):
        return True
"#,
        )
        .unwrap();
        let dict = PyDict::new(py);
        py.run(code.as_c_str(), Some(&dict), None).unwrap();
        dict.get_item("FakeMessage")
            .unwrap()
            .unwrap()
            .call1((text,))
            .unwrap()
            .unbind()
    }

    #[test]
    fn rust_compat_loads_and_dispatches_module() {
        let mut compat = RustCompat::new();
        let source = r#"
from .. import loader, utils

@loader.tds
class ProbeMod(loader.Module):
    strings = {"name": "probe", "hello": "hi {name}"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue(
                "mode", "a", lambda: "mode",
                validator=loader.validators.Choice(["a", "b"])),
            loader.ConfigValue("count", 3, lambda: "count"),
        )

    async def client_ready(self, client, db):
        self.client = client
        db.set("probe", "ready", True)

    @loader.command("greet")
    async def greet_impl(self, message):
        await utils.answer(message, self.string("hello").format(name=utils.get_args_raw(message)))

    async def echocmd(self, message):
        await message.edit("echo:" + utils.get_args_raw(message))

    @loader.watcher
    async def watcher_impl(self, message):
        pass

    async def formcmd(self, message):
        await self.inline.rich_form("<b>pick</b>", message, [[{"text": "A"}]])
"#;
        let commands = compat.load_source("probe", source).unwrap();
        assert!(commands.contains(&"greet".to_string()), "{commands:?}");
        assert!(commands.contains(&"echo".to_string()), "{commands:?}");
        assert!(commands.contains(&"form".to_string()), "{commands:?}");
        assert_eq!(compat.modules[0].watchers.len(), 1);

        Python::attach(|py| {
            let msg = fake_message(py, ".greet world");
            compat.dispatch("greet", msg.clone_ref(py)).unwrap();
            let edits: Vec<String> = msg
                .bind(py)
                .getattr("edits")
                .unwrap()
                .extract()
                .unwrap();
            assert_eq!(edits, vec!["hi world".to_string()]);

            let msg2 = fake_message(py, ".echo ping");
            compat.dispatch("echo", msg2.clone_ref(py)).unwrap();
            let edits2: Vec<String> = msg2
                .bind(py)
                .getattr("edits")
                .unwrap()
                .extract()
                .unwrap();
            assert_eq!(edits2, vec!["echo:ping".to_string()]);

            let msg3 = fake_message(py, ".form");
            compat.dispatch("form", msg3).unwrap();
            assert_eq!(compat.inline.forms.lock().unwrap().len(), 1);

            // Config validation is Rust-side.
            let instance = compat.modules[0].instance.bind(py);
            let config = instance.getattr("config").unwrap();
            assert_eq!(
                config.get_item("mode").unwrap().extract::<String>().unwrap(),
                "a"
            );
            assert!(config.set_item("mode", "zzz").is_err());
            config.set_item("mode", "b").unwrap();
            assert_eq!(
                config.get_item("mode").unwrap().extract::<String>().unwrap(),
                "b"
            );
        });
    }

    #[test]
    fn rust_compat_framework_import_paths() {
        Python::attach(|py| {
            register_modules(py).unwrap();
            let code = std::ffi::CString::new(
                r#"
from core.lib.loader.module_base import ModuleBase, command
from core.lib.loader.module_config import ModuleConfig, ConfigValue, Boolean
from hikka import loader as hikka_loader
from heroku import loader as heroku_loader
from friendly_telegram import loader as ftg_loader
from ataraxia.api import Module as AtaraxiaModule
assert ModuleBase is hikka_loader.Module
import hikka.loader, heroku.loader, hikka.utils, heroku.utils
assert hikka.loader is heroku.loader
assert hikka.utils is heroku.utils
assert hikka_loader.Module is heroku_loader.Module
assert ftg_loader.Module is hikka_loader.Module
assert AtaraxiaModule is ModuleBase
"#,
            )
            .unwrap();
            py.run(code.as_c_str(), None, None).unwrap();
        });
    }


    #[test]
    fn rust_compat_all_framework_dialects() {
        // MCUB dialect: ModuleBase + @command
        let mut compat = RustCompat::new();
        let cmds = compat.load_source("mcub_probe", r#"
from core.lib.loader.module_base import ModuleBase, command, watcher
from core.lib.loader.module_config import ModuleConfig, ConfigValue, Boolean

class McubProbe(ModuleBase):
    name = "McubProbe"
    strings = {"ru": {"hi": "привет"}, "en": {"hi": "hi"}}
    def __init__(self):
        self.config = ModuleConfig(ConfigValue("flag", True, "flag", validator=Boolean()))
    @command("mcubhi")
    async def hi(self, event):
        await event.edit(self.string("hi"))
    @watcher
    async def watch(self, event):
        pass
"#).unwrap();
        assert!(cmds.contains(&"mcubhi".to_string()), "{cmds:?}");
        Python::attach(|py| {
            let msg = fake_message(py, ".mcubhi");
            compat.dispatch("mcubhi", msg.clone_ref(py)).unwrap();
            let edits: Vec<String> = msg.bind(py).getattr("edits").unwrap().extract().unwrap();
            assert_eq!(edits.len(), 1);
        });

        // Hikka / Heroku / FTG / Elys / Ataraxia Rise dialect:
        // from .. import loader, utils + *cmd convention
        for (fw, import_line) in [
            ("hikka", "from hikka import loader, utils, security"),
            ("heroku", "from heroku import loader, utils, security"),
            ("ftg", "from friendly_telegram import loader, utils, security"),
            ("ataraxia_rise", "from ataraxia import loader, utils, security"),
        ] {
            let mut compat = RustCompat::new();
            let source = format!(r#"
{import_line}

@loader.tds
class ProbeMod(loader.Module):
    strings = {{"name": "probe_{fw}"}}
    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue("mode", "a", lambda: "mode",
                validator=loader.validators.Choice(["a", "b"])))
    @loader.owner
    async def probecmd(self, message):
        await utils.answer(message, "ok:" + utils.get_args_raw(message))
    @loader.watcher
    async def watch(self, message):
        pass
"#);
            let cmds = compat.load_source(&format!("probe_{fw}"), &source)
                .unwrap_or_else(|e| panic!("{fw}: {e}"));
            assert!(cmds.contains(&"probe".to_string()), "{fw}: {cmds:?}");
            Python::attach(|py| {
                let msg = fake_message(py, ".probe x");
                compat.dispatch("probe", msg.clone_ref(py)).unwrap();
                let edits: Vec<String> = msg.bind(py).getattr("edits").unwrap().extract().unwrap();
                assert_eq!(edits, vec!["ok:x".to_string()], "{fw}");
            });
        }

        // Ataraxia Ethene dialect: ataraxia.api + filters
        let mut compat = RustCompat::new();
        let cmds = compat.load_source("ethene_probe", r#"
from ataraxia.api import Module, Config, Option, Role, command, watcher, filters, callback

class EtheneProbe(Module):
    strings = {"name": "ethene_probe"}
    def __init__(self):
        self.config = Config(Option("mode", "a", "mode"))
    @command("ethenehi", filters.out & filters.private)
    async def hi(self, message):
        await message.edit("ethene:" + self.config["mode"])
    @callback("btn")
    async def btn(self, call):
        await call.answer("ok")
"#).unwrap();
        assert!(cmds.contains(&"ethenehi".to_string()), "{cmds:?}");
        Python::attach(|py| {
            let msg = fake_message(py, ".ethenehi");
            compat.dispatch("ethenehi", msg.clone_ref(py)).unwrap();
            let edits: Vec<String> = msg.bind(py).getattr("edits").unwrap().extract().unwrap();
            assert_eq!(edits, vec!["ethene:a".to_string()]);
            // filters combine
            let code = std::ffi::CString::new(
                "from ataraxia.api import filters\nf = filters.out & ~filters.group | filters.regex('x')\nassert 'out' in repr(f)"
            ).unwrap();
            py.run(code.as_c_str(), None, None).unwrap();
        });
    }


    /// Real third-party modules per framework, downloaded to
    /// /tmp/harness-modules by the research pass. Skips files
    /// that are absent; dispatch paths chosen to avoid network.
    #[test]
    fn rust_compat_real_framework_modules() {
        let cases: &[(&str, &str, &str)] = &[
            // (file, command, message text)
            ("heroku_tagwatcher.py", "tw", ".tw"),
            ("ftg_nopm.py", "notifoff", ".notifoff"),
            ("ataraxia_ethene_reg_date.py", "regd", ".regd 123456789 987654321"),
            ("ataraxia_rise_Uploader.py", "uplhosts", ".uplhosts"),
        ];
        for (file, command, text) in cases {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/rust_compat")
                .join(file);
            if !path.exists() {
                eprintln!("{file} absent, skipping");
                continue;
            }
            let mut compat = RustCompat::new();
            let commands = compat
                .load_file(&path)
                .unwrap_or_else(|e| panic!("{file} load: {e}"));
            assert!(
                commands.contains(&command.to_string()),
                "{file}: missing {command} in {commands:?}"
            );
            Python::attach(|py| {
                let msg = fake_message(py, text);
                compat
                    .dispatch(command, msg.clone_ref(py))
                    .unwrap_or_else(|e| panic!("{file} dispatch {command}: {e}"));
                let edits: Vec<String> = msg
                    .bind(py)
                    .getattr("edits")
                    .unwrap()
                    .extract()
                    .unwrap();
                assert!(!edits.is_empty(), "{file} {command} produced no edit");
            });
        }
        // MCUB terminal.py: register(kernel) style system module.
        // Loading (exec) must succeed through the Rust surface;
        // command registration needs a kernel object, checked
        // separately once the client bridge exists.
        let terminal = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../your_files/terminal.py");
        if terminal.exists() {
            Python::attach(|py| {
                register_modules(py).unwrap();
                let source = std::fs::read_to_string(&terminal).unwrap();
                let module = PyModule::new(py, "rcub_modules.loaded.terminal").unwrap();
                module.setattr("__package__", "rcub_modules.loaded").unwrap();
                let code = std::ffi::CString::new(source).unwrap();
                py.run(code.as_c_str(), Some(&module.dict()), None)
                    .unwrap_or_else(|e| panic!("terminal.py exec: {e}"));
                assert!(module.dict().contains("register").unwrap());
                // register(kernel) + dispatch .tkill (empty slot)
                // and .t with no args: no subprocess, no network.
                let kernel = Py::new(py, KernelProxy::new(py).unwrap()).unwrap();
                let register_fn = module.dict().get_item("register").unwrap().unwrap();
                let asyncio = PyModule::import(py, "asyncio").unwrap();
                let loop_obj = asyncio.call_method0("new_event_loop").unwrap();
                asyncio
                    .call_method1("set_event_loop", (&loop_obj,))
                    .unwrap();
                // register() schedules _startup via create_task;
                // run it inside the loop via a coroutine wrapper.
                let code = std::ffi::CString::new(
                    "async def _run(register_fn, kernel):\n    register_fn(kernel)\n    await asyncio.sleep(0.05)\n",
                )
                .unwrap();
                let dict = PyDict::new(py);
                dict.set_item("asyncio", &asyncio).unwrap();
                py.run(code.as_c_str(), Some(&dict), None).unwrap();
                let coro = dict
                    .get_item("_run")
                    .unwrap()
                    .unwrap()
                    .call1((register_fn, kernel.clone_ref(py)))
                    .unwrap();
                loop_obj
                    .call_method1("run_until_complete", (coro,))
                    .unwrap_or_else(|e| panic!("terminal register: {e}"));
                let handlers = {
                    let bound = kernel.bind(py);
                    let borrowed = bound.borrow();
                    let reg = borrowed.register.bind(py);
                    let reg_borrowed = reg.borrow();
                    reg_borrowed.handlers.clone()
                };
                for cmd in ["t", "tkill", "ti", "iterm"] {
                    assert!(
                        handlers.lock().unwrap().contains_key(cmd),
                        "terminal command {cmd} not registered"
                    );
                }
                let proxy = Py::new(
                    py,
                    MessageProxy::new(Some(".tkill".into()), 123, 42, 7, true),
                )
                .unwrap();
                let handler = handlers
                    .lock()
                    .unwrap()
                    .get("tkill")
                    .unwrap()
                    .clone_ref(py);
                let result = handler
                    .bind(py)
                    .call1((proxy.clone_ref(py),))
                    .unwrap();
                loop_obj
                    .call_method1("run_until_complete", (result,))
                    .unwrap_or_else(|e| panic!("terminal tkill dispatch: {e}"));
                let client_edits = {
                    let bound = kernel.bind(py);
                    let borrowed = bound.borrow();
                    let client = borrowed.client.bind(py);
                    let client_borrowed = client.borrow();
                    client_borrowed.edits.clone()
                };
                assert!(
                    !client_edits.lock().unwrap().is_empty(),
                    "tkill produced no client edit"
                );
                let _ = loop_obj.call_method0("close");
            });
        }
    }

    /// Real complex module harness: cluetest.py (951 lines,
    /// `from .. import loader, utils`) loads through the Rust
    /// compat and its commands dispatch. aiohttp is not installed
    /// in the system python, so the harness registers a minimal
    /// import stub for it (import-time only; dispatched commands
    /// here do not touch the network).
    #[test]
    fn rust_compat_loads_real_cluetest_module() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../your_files/cluetest.py");
        if !path.exists() {
            eprintln!("cluetest.py not present, skipping harness");
            return;
        }
        Python::attach(|py| {
            register_modules(py).unwrap();
            let sys = PyModule::import(py, "sys").unwrap();
            let modules = sys.getattr("modules").unwrap();
            if modules.get_item("aiohttp").map(|v| v.is_none()).unwrap_or(true) {
                let stub = PyModule::new(py, "aiohttp").unwrap();
                let code = std::ffi::CString::new(
                    "class ClientTimeout:\n    def __init__(self, **kw): pass\nclass ClientSession:\n    pass\nclass ClientError(Exception):\n    pass\n",
                )
                .unwrap();
                py.run(code.as_c_str(), Some(&stub.dict()), None).unwrap();
                modules.set_item("aiohttp", stub).unwrap();
            }
        });
        let mut compat = RustCompat::new();
        let commands = compat.load_file(&path).unwrap();
        for expected in ["glm", "provider", "models", "img", "val"] {
            assert!(
                commands.contains(&expected.to_string()),
                "missing {expected} in {commands:?}"
            );
        }
        Python::attach(|py| {
            // .provider freeai -> config switch + answer edit
            let msg = fake_message(py, ".provider freeai");
            compat.dispatch("provider", msg.clone_ref(py)).unwrap();
            let instance = compat.modules[0].instance.bind(py);
            let config = instance.getattr("config").unwrap();
            assert_eq!(
                config
                    .get_item("provider")
                    .unwrap()
                    .extract::<String>()
                    .unwrap(),
                "freeai"
            );
            // .models -> inline rich_form recorded by Rust InlineManager
            let msg2 = fake_message(py, ".models img");
            compat.dispatch("models", msg2).unwrap();
            assert!(
                !compat.inline.forms.lock().unwrap().is_empty(),
                "rich_form not recorded"
            );
            // .glm with no question -> honest answer, no network
            let msg3 = fake_message(py, ".glm");
            compat.dispatch("glm", msg3.clone_ref(py)).unwrap();
            let edits: Vec<String> = msg3
                .bind(py)
                .getattr("edits")
                .unwrap()
                .extract()
                .unwrap();
            assert!(!edits.is_empty(), "glm no-question produced no edit");
        });
    }
    fn run_py(code: &str) {
        Python::attach(|py| {
            register_modules(py).unwrap();
            let dict = PyDict::new(py);
            let code = std::ffi::CString::new(code).unwrap();
            if let Err(err) = py.run(code.as_c_str(), Some(&dict), None) {
                let traceback = PyModule::import(py, "traceback")
                    .and_then(|m| {
                        m.call_method1(
                            "format_exception",
                            (err.get_type(py), err.value(py), err.traceback(py)),
                        )
                    })
                    .and_then(|lines| lines.extract::<Vec<String>>())
                    .map(|lines| lines.join(""))
                    .unwrap_or_else(|_| err.to_string());
                panic!("python check failed:\n{traceback}");
            }
        });
    }

    #[test]
    fn rust_compat_tl_registry() {
        run_py(
            r#"
from telethon.tl.types import User, PeerUser, MessageEntityMentionName
from herokutl.tl.types import User as HerokuUser
from hikkatl.types import User as HikkaUser
from telethon.types import User as TopUser
assert User is HerokuUser is HikkaUser is TopUser
assert User.CONSTRUCTOR_ID != 0
assert "id" in User._fields
user = User(id=42, first_name="Emi")
assert user.id == 42 and user.first_name == "Emi"
assert user.username is None
assert user.to_dict()["id"] == 42
assert "User" in repr(user) and "42" in user.stringify()
assert User(id=1) == User(id=1)
assert hash(User(id=1)) == hash(User(id=1))
try:
    user.no_such_attr_xyz
    raise AssertionError("unknown attr must fail")
except AttributeError:
    pass
raw = bytes(user)
assert raw[:4] == User.CONSTRUCTOR_ID.to_bytes(4, "little")
assert b"Emi" in raw
from telethon.tl.functions.account import CheckUsernameRequest
from telethon.tl.tlobject import TLObject, TLRequest
assert CheckUsernameRequest.CONSTRUCTOR_ID == 0x2714d86c
assert issubclass(CheckUsernameRequest, TLRequest)
assert issubclass(User, TLObject)
req = CheckUsernameRequest(username="emi")
assert req.username == "emi"
from telethon.tl import alltlobjects
assert alltlobjects["User"] is User
assert "User" in alltlobjects
assert len(alltlobjects) > 1000
import telethon.tl.types as tl_types
assert "User" in dir(tl_types)
assert len(tl_types.__all__) > 1000
try:
    tl_types.NoSuchTlTypeXyz
    raise AssertionError("unknown TL type must fail")
except AttributeError:
    pass
from telethon.errors import FloodWaitError, RPCError, UsernameOccupiedError
assert issubclass(FloodWaitError, RPCError)
err = FloodWaitError("flood", 30)
assert err.seconds == 30 and err.message == "flood"
assert issubclass(UsernameOccupiedError, RPCError)
from telethon import events
builder = events.NewMessage(pattern="hi", incoming=True)
assert builder._event_type == "NewMessage"
assert builder.pattern == "hi"
from telethon.extensions import BinaryReader
import struct
reader = BinaryReader(struct.pack("<iq", 7, -9) + b"\x03abc\x00")
assert reader.read_int() == 7
assert reader.read_long() == -9
assert reader.tgread_string() == "abc"
from telethon.sessions import MemorySession, StringSession
assert MemorySession().save() is None
assert StringSession("sess").save() == "sess"
from telethon.helpers import generate_random_long
assert isinstance(generate_random_long(), int)
from telethon.utils import get_peer_id, resolve_id
assert get_peer_id(PeerUser(5)) == 5
assert resolve_id(5) == (5, "user")
import telethon
assert telethon._rcub_stub is True
assert telethon.TelegramClient is not None
"#,
        );
    }

    #[test]
    fn rust_compat_pointers_and_middleware() {
        run_py(
            r#"
from heroku.database import Database, PointerDict, PointerList
from heroku.pointers import (
    PointerDict as PD2, NamedTupleMiddlewareDict,
    NamedTupleMiddlewareList, BaseSerializingMiddlewareDict,
)
assert PointerDict is PD2
db = Database()
pointer = db.pointer("mod", "items", {})
assert isinstance(pointer, dict)
pointer["a"] = {"nested": [1, 2]}
pointer["a"]["nested"].append(3)
assert db.get("mod", "items") == {"a": {"nested": [1, 2, 3]}}
pointer |= {"b": 2}
assert pointer["b"] == 2
assert pointer.todict() == {"a": {"nested": [1, 2, 3]}, "b": 2}
assert type(pointer.copy()) is dict
lst = db.pointer("mod", "lst", [])
assert isinstance(lst, list)
lst.append({"x": 1})
lst[0]["x"] = 2
lst += [3]
assert db.get("mod", "lst") == [{"x": 2}, 3], db.get("mod", "lst")
assert lst.tolist() == [{"x": 2}, 3], lst.tolist()
assert db.pointer("mod", "scalar", 5) == 5
scoped = db.pointer("scoped_key", {"k": 1}) if False else None
from collections import namedtuple
Item = namedtuple("Item", ["name", "count"])
typed = db.pointer("mod", "typed", {}, item_type=Item)
typed["one"] = Item("one", 1)
assert typed["one"].count == 1
assert db.get("mod", "typed") == {"one": {"name": "one", "count": 1}}
middleware = NamedTupleMiddlewareDict(db.pointer("mod", "mw", {}), Item)
middleware["two"] = Item("two", 2)
assert middleware["two"].name == "two"
assert db.get("mod", "mw") == {"two": {"name": "two", "count": 2}}
mw_list = NamedTupleMiddlewareList(db.pointer("mod", "mwl", []), Item)
mw_list.append(Item("three", 3))
assert mw_list[0].count == 3
class UpperMiddleware(BaseSerializingMiddlewareDict):
    def serialize(self, value):
        return value.upper()
    def deserialize(self, value):
        return value.lower()
upper = UpperMiddleware(db.pointer("mod", "upper", {}))
upper["k"] = "abc"
assert upper["k"] == "abc"
assert db.get("mod", "upper") == {"k": "ABC"}
bucket = db.get("bucketmod")
bucket["x"] = 1
assert db.get("bucketmod", "x") == 1
"#,
        );
    }

    #[test]
    fn rust_compat_inline_units() {
        run_py(
            r#"
import asyncio
from heroku.inline.core import InlineManager, InlineCall, BotMessage, InlineQuery
from heroku.inline.form import Form
from heroku.inline.gallery import Gallery
from heroku.inline.list import List
from heroku.inline.query_gallery import QueryGallery
from heroku.inline.events import Events
from heroku.inline.bot_pm import BotPM
from heroku.inline.token_obtainment import TokenObtainment
from heroku.inline.types import BotInlineCall
from heroku.inline.utils import (
    InlineMarkupBuilder, generate_markup, process_buttons,
    sanitise_text, build_pagination, VALID_BUTTON_STYLES,
)
assert "danger" in VALID_BUTTON_STYLES
manager = InlineManager()
async def main():
    msg = await manager.form("pick", buttons=[{"text": "A"}, {"text": "B"}])
    assert msg.form["buttons"] == [[{"text": "A"}, {"text": "B"}]]
    async def cb(call):
        return True
    msg2 = await manager.form("x", buttons=[[{"text": "Go", "callback": cb}]])
    token = msg2.form["buttons"][0][0]["data"]
    assert token.startswith("rcub_cb_")
    gallery = await manager.gallery("cap", ["a.jpg"])
    assert gallery.form["kind"] == "gallery"
    lst = await manager.list("items", ["one", "two"])
    assert lst.form["kind"] == "list"
    return msg
asyncio.run(main())
markup = generate_markup([{"text": "A", "callback_data": "x"}])
assert markup["inline_keyboard"][0][0]["data"] == "x"
rows = process_buttons([[{"text": "A"}]])
assert rows.get("inline_keyboard") == [[{"text": "A"}]]
builder = InlineMarkupBuilder()
builder.add("A", url="https://example.com").row({"text": "B"})
assert builder.build()[0][0]["text"] == "A"
assert sanitise_text("  <tg-emoji emoji-id='1'>🔥</tg-emoji> hi ") == "🔥 hi"
pagination = build_pagination(lambda n: None, 3, current_page=2)
assert any("· 2 ·" in btn["text"] for row in pagination for btn in row)
call = InlineCall("data", "unit1", manager, chat_id=5, message_id=6, from_user_id=7)
assert call.data == "data" and call.chat_id == 5 and call.from_user.id == 7, (call.data, call.chat_id, call.from_user)
bot_msg = BotMessage(5, 6, manager, "unit2")
assert bot_msg.chat_id == 5 and bot_msg.unit_id == "unit2"
query = InlineQuery(query_id=1, query="hi", offset="", user_id=7)
assert query.query == "hi"
assert issubclass(BotInlineCall, InlineCall)
form_unit = Form(manager)
assert form_unit.inline_manager is manager
events_unit = Events(manager)
events_unit.register_bot_update_handler(lambda update: None)
bot_pm = BotPM(manager)
bot_pm.set_fsm_state(7, "waiting")
assert bot_pm.get_fsm_state(7) == "waiting"
try:
    TokenObtainment(manager).obtain_token()
    raise AssertionError("token must be honest")
except NotImplementedError:
    pass
"#,
        );
    }

    #[test]
    fn rust_compat_ftg_database() {
        run_py(
            r#"
import asyncio, json, os, tempfile
from friendly_telegram.database.frontend import Database, NotifyingFuture
from friendly_telegram.database.local_backend import LocalBackend
from friendly_telegram.database.backend import CloudBackend
db = Database()
assert isinstance(db, dict)
seen = []
future = db.set("mod", "key", {"a": 1})
assert isinstance(future, NotifyingFuture)
future.on_await = lambda: seen.append(True)
async def main():
    await future
    assert db.get("mod", "key") == {"a": 1}
    other = Database()
    assert other.get("mod", "key") == {"a": 1}
    pointer = db.pointer("mod", "items", [])
    pointer.append(1)
    assert db.get("mod", "items") == [1]
    await db.db_set("mod", "async_key", 2)
    assert await db.db_get("mod", "async_key") == 2
    await db.db_delete("mod", "async_key")
    assert db.get("mod", "async_key") is None
    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "db.json")
        backend = LocalBackend(path)
        await backend.init()
        await backend.do_upload(json.dumps({"mod": {"k": 3}}))
        assert json.loads(await backend.do_download()) == {"mod": {"k": 3}}
    cloud = CloudBackend()
    await cloud.do_upload(json.dumps({"cloudmod": {"k": 4}}))
    assert json.loads(await cloud.do_download())["cloudmod"] == {"k": 4}
asyncio.run(main())
assert seen == [True]
"#,
        );
    }

    #[test]
    fn rust_compat_ethene_guard_filters() {
        run_py(
            r#"
import asyncio
from types import SimpleNamespace as NS
from ataraxia.api import Role, filters
from ataraxia.runtime.guard import Guard, Grant, Place
from ataraxia.runtime.specs import Spec
assert str(Role.EVERYONE) == "everyone"
assert Role("admin:ban_users") == Role.ADMIN_BAN_USERS
msg = NS(out=True, outgoing=True, is_private=True, is_group=False,
         is_channel=False, chat_id=42, sender_id=42, raw_text=".hi there",
         text=".hi there", media=None, photo=None, document=None,
         file=None, sticker=None, fwd_from=None, reply_to_msg_id=None,
         mentioned=False, via_bot_id=None)
assert filters.out(msg) and filters.private(msg)
assert not filters.group(msg)
assert filters.command(msg) and filters.text(msg)
assert (filters.out & filters.private)(msg)
assert (filters.group | filters.private)(msg)
assert (~filters.group)(msg)
assert filters.chat(42)(msg) and filters.user(42)(msg)
assert filters.regex(r"hi")(msg)
try:
    bool(filters.out)
    raise AssertionError("bool(filter) must fail")
except TypeError:
    pass
guard = Guard(owner_id=1001)
def allows(*args):
    async def wrap():
        return await guard.allows(*args)
    return asyncio.run(wrap())
spec = Spec("command", "hello", access=["everyone"])
assert allows(2002, "mymod", spec, msg)
dangerous = Spec("command", "wipe", access=["everyone"], dangerous=True)
assert not allows(2002, "mymod", dangerous, msg)
guard.allow(Grant("user:2002", "mymod.wipe"))
assert allows(2002, "mymod", dangerous, msg)
assert guard.deny("user:2002", "mymod.wipe")
assert not allows(2002, "mymod", dangerous, msg)
assert allows(1001, "mymod", dangerous, msg)
guard.set_group("friends", [3003])
guard.allow(Grant("group:friends", "mymod.*"))
assert allows(3003, "mymod", dangerous, msg)
expired = Grant("user:4004", "mymod.wipe", until=1)
guard.allow(expired)
assert not allows(4004, "mymod", dangerous, msg)
pm_spec = Spec("command", "pmcmd", access=["pm"])
assert allows(42, "mymod", pm_spec, msg)
assert not allows(43, "mymod", pm_spec, msg)
group_msg = NS(is_private=False, is_group=True, is_channel=False,
               chat_id=-100123, sender_id=5005, raw_text="x", text="x",
               sender_perms=NS(is_member=True, is_admin=False,
                               is_creator=False, banned=False,
                               has_left=False))
member_spec = Spec("command", "gcmd", access=["member"])
assert allows(5005, "mymod", member_spec, group_msg)
admin_spec = Spec("command", "acmd", access=["admin"])
assert not allows(5005, "mymod", admin_spec, group_msg)
place = Place.from_message(group_msg)
assert place.kind == "group" and place.id == -100123
"#,
        );
    }

    #[test]
    fn rust_compat_atx_packages() {
        if false && std::process::Command::new("zstd")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("zstd absent, skipping .atx test");
            return;
        }
        run_py(
            r#"
import os, tempfile
from ataraxia.pack import pack, read, install, hash, SourceError
files = {
    "module.toml": b'api = 1\nid = "probe_mod"\nname = "Probe"\nversion = "1.0"\n',
    "__init__.py": b"from ataraxia.api import Module, command\n\nclass Probe(Module):\n    @command('probe')\n    async def probe_cmd(self, event, args):\n        pass\n",
    "locales/en.json": b'{"hello": "hi"}',
    "__pycache__/junk.pyc": b"junk",
}
data = pack(files)
assert data[:4] == bytes([0x28, 0xb5, 0x2f, 0xfd])
read_files, meta = read(data)
assert meta.id == "probe_mod" and meta.name == "Probe"
assert "__init__.py" in read_files
assert "__pycache__/junk.pyc" not in read_files
assert hash(files) == hash(dict(files))
with tempfile.TemporaryDirectory() as tmp:
    installed = install(data, tmp)
    assert installed.id == "probe_mod"
    assert os.path.exists(os.path.join(tmp, "probe_mod.py"))
    assert os.path.exists(os.path.join(tmp, ".ataraxia", "probe_mod", "__init__.py"))
def expect(reason, payload):
    try:
        read(payload)
    except SourceError as error:
        assert error.reason == reason, (error.reason, reason)
        return
    raise AssertionError(f"expected {reason}")
expect("web_page", b"<html>nope</html>")
expect("old_format", b"just text")
bad_api = dict(files)
bad_api["module.toml"] = b'api = 2\nid = "probe_mod"\n'
try:
    pack(bad_api)
    raise AssertionError("bad api must fail")
except SourceError as error:
    assert error.reason == "bad_api"
bad_id = dict(files)
bad_id["module.toml"] = b'api = 1\nid = "Bad Id"\n'
try:
    pack(bad_id)
    raise AssertionError("bad id must fail")
except SourceError as error:
    assert error.reason == "bad_id"
unknown = dict(files)
unknown["module.toml"] = b'api = 1\nid = "probe_mod"\nnope = "x"\n'
try:
    pack(unknown)
    raise AssertionError("unknown field must fail")
except SourceError as error:
    assert error.reason == "unknown_field"
syntax = dict(files)
syntax["__init__.py"] = b"def broken(:\n"
try:
    pack(syntax)
    raise AssertionError("syntax must fail")
except SourceError as error:
    assert error.reason == "syntax"
"#,
        );
    }

    #[test]
    fn rust_compat_surface_tree() {
        run_py(
            r#"
import hikka.loader, heroku.loader
assert hikka.loader is heroku.loader
from heroku.inline.tl import TelethonBot
from heroku.pointers import PointerDict
from heroku.database import PointerDict as PD2
assert PointerDict is PD2
from heroku.main import heroku
assert heroku.ready.is_set()
from heroku.validators import ALLOWED_EMOJIS, ConfigAllowedTypes
from ataraxia.inline.screens import Screen, COPY_LIMIT
assert COPY_LIMIT == 256
from ataraxia.runtime.source import API, Meta, SourceError
assert API == 1
from ataraxia.emoji import ok, render_text, plain
assert render_text("{e.ok}", False) == str(ok)
assert plain("<tg-emoji emoji-id='1'>🔥</tg-emoji>") == "🔥"
from friendly_telegram.database.frontend import Database as FtgDatabase
from friendly_telegram.translations.core import Translator
from core.lib.loader.hikka_compat.validators import Choice
from core.lib.types import Event, Message
try:
    import ataraxia.no_such_submodule_xyz
    raise AssertionError("unknown ataraxia submodule must fail")
except ImportError:
    pass
try:
    import rcub_modules.no_such_submodule_xyz
    raise AssertionError("unknown rcub_modules submodule must fail")
except ImportError:
    pass
from heroku.geek import geek_compat
rewritten = geek_compat("from ..inline import InlineCall, rand\nx = self.inline._bot\n")
assert "from ..inline.types import InlineCall" in rewritten
assert "from ..utils import rand" in rewritten
assert "self.inline.bot" in rewritten
"#,
        );
    }

    #[test]
    fn rust_compat_hikka_mcub_fixtures() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/rust_compat");
        // Hikka quickstart: no commands, callback handler + load.
        let hikka = base.join("hikka_quickstart.py");
        if hikka.exists() {
            let mut compat = RustCompat::new();
            compat
                .load_file(&hikka)
                .unwrap_or_else(|e| panic!("hikka_quickstart load: {e}"));
            assert_eq!(compat.modules.len(), 1);
        }
        // MCUB switch_inline: real commands.
        let mcub = base.join("mcub_switch_inline.py");
        if mcub.exists() {
            let mut compat = RustCompat::new();
            let commands = compat
                .load_file(&mcub)
                .unwrap_or_else(|e| panic!("mcub_switch_inline load: {e}"));
            assert!(
                commands.iter().any(|c| c.contains("inline")),
                "mcub commands: {commands:?}"
            );
        }
    }

    #[test]
    fn rust_compat_client_rpc_and_routes() {
        // Fake kernel ActionHandler: record actions, answer JSON.
        let seen: Arc<Mutex<Vec<serde_json::Value>>> =
            Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        set_action_handler(Some(Arc::new(move |action| {
            seen2.lock().unwrap().push(action.clone());
            Ok(match action["kind"].as_str().unwrap_or("") {
                "get_me" => serde_json::json!(
                    {"id": 42, "first_name": "Emi"}),
                "send_message" => serde_json::json!(
                    {"id": 7, "chat_id": action["chat_id"]}),
                "send_file" => serde_json::json!({"id": 8}),
                _ => serde_json::json!(true),
            })
        })));
        let mut compat = RustCompat::new();
        compat
            .load_source(
                "rpctest",
                r#"
from .. import loader

class RpcMod(loader.Module):
    strings = {"name": "RpcTest"}

    async def rpccmd(self, message):
        me = await self.client.get_me()
        sent = await self.client.send_message(123, "hi")
        await self.client.send_file(123, "x.png")
        await message.edit(f"{me.first_name} {sent.id}")

    async def on_newmessage(self, message):
        await message.reply("event-ok")

    async def test_inline_handler(self, message):
        await message.reply("inline-ok")
"#,
            )
            .expect("load rpctest");
        let (edits, _replies, _deleted) = compat
            .dispatch_text("rpc", ".rpc", 123, 42, 1)
            .expect("dispatch rpc");
        assert_eq!(edits, vec!["Emi 7".to_string()], "{edits:?}");
        let kinds: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|a| a["kind"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(kinds, vec!["get_me", "send_message", "send_file"]);
        // event route
        let (_e, replies) = compat
            .dispatch_event("newmessage", "hello", 123, 42, 2)
            .expect("event");
        assert_eq!(replies, vec!["event-ok".to_string()]);
        // inline + chosen routes
        let (_e, replies) =
            compat.run_inline("q", 123, 42).expect("inline");
        assert_eq!(replies, vec!["inline-ok".to_string()]);
        let (_e, replies) = compat
            .run_chosen("", "typed", 123, 42, 3)
            .expect("chosen");
        assert_eq!(replies, vec!["inline-ok".to_string()]);
        // eval route with client local
        let out = compat
            .eval_code("me = await client.get_me()\nreturn me.id", 123, 42, 4)
            .expect("eval");
        assert_eq!(out, "42", "{out}");
        set_action_handler(None);
    }
}

//! Programs that Windows lets others drive (COM automation): what they offer and how to call it.

use std::{collections::BTreeMap, mem::ManuallyDrop, sync::mpsc, thread, time::Duration};

use serde_json::{Value, json};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, HANDLE, RPC_E_CALL_REJECTED, RPC_E_DISCONNECTED,
            RPC_E_SERVERCALL_RETRYLATER,
        },
        System::{
            Com::*,
            Diagnostics::ToolHelp::*,
            JobObjects::*,
            Ole::*,
            Threading::{
                OpenProcess, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
                TerminateProcess, WaitForSingleObject,
            },
            Variant::*,
        },
    },
    core::{BSTR, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR},
};
use windows_registry::CLASSES_ROOT;

use crate::{
    connection::{Given, Object, Tool, number},
    step::{Arg, Link, Step},
};

type Is<T> = Result<T, String>;

const NOT_GIVEN: HRESULT = HRESULT(0x8002_0004_u32 as i32);
const WRONG_COUNT: HRESULT = HRESULT(0x8002_000E_u32 as i32);
const NO_NAME: HRESULT = HRESULT(0x8002_0006_u32 as i32);
const NO_ITEM: HRESULT = HRESULT(0x8002_000B_u32 as i32);
const SAID_WHY: HRESULT = HRESULT(0x8002_0009_u32 as i32);
const GONE: HRESULT = HRESULT(0x8007_06BA_u32 as i32);

pub fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn say(e: &windows::core::Error) -> String {
    e.message().trim().to_string()
}

// ---------------------------------------------------------------- what is installed

/// The program behind a registered name: its class and, if it is a program of its own, its file.
pub struct Door {
    pub name: String,
    pub class: String,
    pub exe: Option<String>,
}

fn read(path: &str) -> Option<String> {
    CLASSES_ROOT
        .open(path)
        .ok()?
        .get_string("")
        .ok()
        .filter(|s| !s.is_empty())
}

/// `"C:\a b\x.exe" /automation` and `C:\a b\x.exe /automation` are both used.
fn exe(line: &str) -> Option<String> {
    let line = line.trim();
    let path = match line.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => &line[..line.to_ascii_lowercase().find(".exe")? + 4],
    };
    Some(path.to_string())
}

pub fn door(name: &str) -> Is<Door> {
    let class = read(&format!("{name}\\CLSID"))
        .ok_or_else(|| format!("no program on this computer is registered as {name}"))?;
    let exe = read(&format!("CLSID\\{class}\\LocalServer32")).and_then(|l| exe(&l));
    Ok(Door {
        name: name.into(),
        class,
        exe,
    })
}

/// Every program with a registered name, without the version at the end of it.
pub fn doors() -> Vec<Door> {
    let Ok(names) = CLASSES_ROOT.keys() else {
        return Vec::new();
    };
    let mut all: Vec<Door> = names
        .filter(|n| {
            n.contains('.')
                && !n.starts_with('.')
                && !n
                    .rsplit('.')
                    .next()
                    .is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter(|n| crate::rules::object(n).is_ok())
        .filter_map(|n| door(&n).ok())
        .filter(|d| {
            d.exe
                .as_ref()
                .is_some_and(|e| std::path::Path::new(e).is_file())
        })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

// ---------------------------------------------------------------- what it offers

#[derive(Clone)]
pub struct Takes {
    pub name: String,
    pub kind: String,
    pub optional: bool,
}

#[derive(Clone)]
pub struct Member {
    id: i32,
    pub name: String,
    pub about: String,
    pub takes: Vec<Takes>,
    pub gives: String,
    pub hidden: bool,
    pub method: bool,
    pub can_read: bool,
    pub can_set: bool,
    next: Option<ITypeInfo>,
}

pub struct Kind {
    pub name: String,
    pub members: Vec<Member>,
}

fn title(info: &ITypeInfo, id: i32) -> (String, String) {
    let (mut name, mut about, mut n) = (BSTR::new(), BSTR::new(), 0);
    unsafe {
        let _ = info.GetDocumentation(id, Some(&mut name), Some(&mut about), &mut n, None);
    }
    (name.to_string(), about.to_string())
}

fn shape(info: &ITypeInfo) -> Option<TYPEATTR> {
    unsafe {
        let a = info.GetTypeAttr().ok()?;
        let copy = *a;
        info.ReleaseTypeAttr(a);
        Some(copy)
    }
}

/// The interface that says what an object can do.
fn dispatch(info: ITypeInfo) -> Option<ITypeInfo> {
    let a = shape(&info)?;
    let of = |i: u32| unsafe { info.GetRefTypeInfo(info.GetRefTypeOfImplType(i).ok()?).ok() };
    if a.typekind == TKIND_DISPATCH {
        return Some(info);
    }
    if a.typekind == TKIND_COCLASS {
        let main = (0..u32::from(a.cImplTypes))
            .find(|&i| unsafe { info.GetImplTypeFlags(i) }.is_ok_and(|f| f.0 & 3 == 1));
        return dispatch(of(main.unwrap_or(0))?);
    }
    if a.typekind == TKIND_INTERFACE && a.wTypeFlags & TYPEFLAG_FDUAL.0 as u16 != 0 {
        return of(u32::MAX);
    }
    None
}

/// The name of a type, and what it offers if it is an object.
fn describe(info: &ITypeInfo, t: &TYPEDESC) -> (String, Option<ITypeInfo>) {
    let plain = |s: &str| (s.to_string(), None);
    match t.vt {
        VT_PTR => describe(info, unsafe { &*t.Anonymous.lptdesc }),
        VT_USERDEFINED => {
            let Ok(to) = (unsafe { info.GetRefTypeInfo(t.Anonymous.hreftype) }) else {
                return plain("object");
            };
            let name = title(&to, -1).0;
            match shape(&to) {
                Some(a) if a.typekind == TKIND_ALIAS => describe(&to, &a.tdescAlias),
                _ => (name, dispatch(to)),
            }
        }
        VT_BSTR | VT_LPSTR | VT_LPWSTR => plain("text"),
        VT_BOOL => plain("yes or no"),
        VT_DATE => plain("date"),
        VT_DISPATCH | VT_UNKNOWN => plain("object"),
        VT_VOID | VT_HRESULT => plain(""),
        VT_VARIANT => plain("anything"),
        VT_SAFEARRAY => plain("table"),
        _ => plain("number"),
    }
}

pub fn members(info: &ITypeInfo) -> Kind {
    let mut all: Vec<Member> = Vec::new();
    let a = shape(info).unwrap_or_default();
    for i in 0..u32::from(a.cFuncs) {
        unsafe {
            let Ok(f) = info.GetFuncDesc(i) else { continue };
            let d = &*f;
            if d.wFuncFlags.0 & FUNCFLAG_FRESTRICTED.0 == 0 {
                let mut names = vec![BSTR::new(); d.cParams as usize + 1];
                let mut n = 0;
                let _ = info.GetNames(d.memid, &mut names, &mut n);
                let get = d.invkind == INVOKE_PROPERTYGET;
                let method = d.invkind == INVOKE_FUNC;
                let takes = (0..d.cParams as usize)
                    .filter_map(|p| {
                        let e = &*d.lprgelemdescParam.add(p);
                        let flags = e.Anonymous.paramdesc.wParamFlags.0;
                        (flags & PARAMFLAG_FRETVAL.0 == 0).then(|| Takes {
                            name: names[p + 1].to_string(),
                            kind: describe(info, &e.tdesc).0,
                            optional: flags & PARAMFLAG_FOPT.0 != 0,
                        })
                    })
                    .collect();
                let (gives, next) = describe(info, &d.elemdescFunc.tdesc);
                let (name, about) = title(info, d.memid);
                match all.iter_mut().find(|m| m.id == d.memid) {
                    Some(m) if get || method => {
                        (m.can_read, m.method, m.gives, m.next, m.takes) =
                            (true, method, gives, next, takes);
                    }
                    Some(m) => m.can_set = true,
                    None => {
                        let read = get || method;
                        let (gives, next, takes) = if read {
                            (gives, next, takes)
                        } else {
                            (String::new(), None, Vec::new())
                        };
                        all.push(Member {
                            id: d.memid,
                            name,
                            about,
                            takes,
                            gives,
                            hidden: d.wFuncFlags.0 & FUNCFLAG_FHIDDEN.0 != 0,
                            method,
                            can_read: read,
                            can_set: !read,
                            next,
                        });
                    }
                }
            }
            info.ReleaseFuncDesc(f);
        }
    }
    for i in 0..u32::from(a.cVars) {
        unsafe {
            let Ok(v) = info.GetVarDesc(i) else { continue };
            let d = &*v;
            let (name, about) = title(info, d.memid);
            let (gives, next) = describe(info, &d.elemdescVar.tdesc);
            all.push(Member {
                id: d.memid,
                name,
                about,
                takes: Vec::new(),
                gives,
                hidden: d.wVarFlags.0 & VARFLAG_FHIDDEN.0 != 0,
                method: false,
                can_read: true,
                can_set: d.wVarFlags.0 & VARFLAG_FREADONLY.0 == 0,
                next,
            });
            info.ReleaseVarDesc(v);
        }
    }
    all.sort_by_key(|m| m.name.to_lowercase());
    Kind {
        name: title(info, -1).0,
        members: all,
    }
}

/// The registered type libraries in a folder.
fn beside(folder: &str) -> Vec<String> {
    let mut all = Vec::new();
    let Ok(libs) = CLASSES_ROOT.open("TypeLib") else {
        return all;
    };
    for lib in libs.keys().into_iter().flatten() {
        for version in libs
            .open(&lib)
            .and_then(|k| Ok(k.keys()?.collect::<Vec<_>>()))
            .unwrap_or_default()
        {
            for bits in ["win64", "win32"] {
                let file = read(&format!("TypeLib\\{lib}\\{version}\\0\\{bits}"));
                all.extend(file.filter(|f| {
                    f.to_lowercase()
                        .rsplit_once('\\')
                        .is_some_and(|f| f.0 == folder)
                }));
            }
        }
    }
    all.dedup();
    all
}

/// What a program says about itself. Read from its type library, so nothing is started.
pub struct Book {
    lib: ITypeLib,
    pub top: ITypeInfo,
}

impl Book {
    pub fn of(door: &Door) -> Is<Self> {
        let none = || format!("{} doesn't publish what it can do", door.name);
        let class = &door.class;
        let id = GUID::try_from(class.trim_matches(['{', '}'])).map_err(|_| none())?;
        if let Some(lib) = read(&format!("CLSID\\{class}\\TypeLib")) {
            let guid = GUID::try_from(lib.trim_matches(['{', '}'])).map_err(|_| none())?;
            let versions = CLASSES_ROOT
                .open(format!("TypeLib\\{lib}"))
                .and_then(|k| Ok(k.keys()?.collect::<Vec<_>>()))
                .unwrap_or_default();
            for v in versions.iter().rev() {
                let Some((a, b)) = v.split_once('.') else {
                    continue;
                };
                let (Ok(a), Ok(b)) = (u16::from_str_radix(a, 16), u16::from_str_radix(b, 16))
                else {
                    continue;
                };
                if let Ok(lib) = unsafe { LoadRegTypeLib(&guid, a, b, 0) }
                    && let Some(top) = unsafe { lib.GetTypeInfoOfGuid(&id) }
                        .ok()
                        .and_then(dispatch)
                {
                    return Ok(Self { lib, top });
                }
            }
        }
        // Some keep it only inside their own file, and some in a file next to it.
        let file = door
            .exe
            .clone()
            .or_else(|| read(&format!("CLSID\\{class}\\InprocServer32")))
            .ok_or_else(none)?;
        let folder = file.rsplit_once('\\').map_or("", |f| f.0).to_lowercase();
        let near = beside(&folder);
        for f in std::iter::once(&file).chain(&near) {
            if let Ok(lib) = unsafe { LoadTypeLibEx(&HSTRING::from(f.as_str()), REGKIND_NONE) }
                && let Some(top) = unsafe { lib.GetTypeInfoOfGuid(&id) }
                    .ok()
                    .and_then(dispatch)
            {
                return Ok(Self { lib, top });
            }
        }
        Err(none())
    }

    /// The program's named numbers, such as `xlTypePDF`.
    pub fn constants(&self) -> BTreeMap<String, i32> {
        constants(&self.lib)
    }

    /// The names of all members of all its objects.
    fn words(&self) -> Vec<String> {
        let mut all = Vec::new();
        for i in 0..unsafe { self.lib.GetTypeInfoCount() } {
            if let Some(info) = unsafe { self.lib.GetTypeInfo(i) }.ok().and_then(dispatch) {
                all.extend(
                    members(&info)
                        .members
                        .into_iter()
                        .map(|m| m.name.to_lowercase()),
                );
            }
        }
        all.sort();
        all.dedup();
        all
    }

    /// Walks `Workbooks.Open`, for `look`.
    pub fn walk(&self, path: &str) -> Is<Kind> {
        let mut at = self.top.clone();
        for word in path.split('.').filter(|w| !w.is_empty()) {
            let kind = members(&at);
            let m = kind
                .members
                .into_iter()
                .find(|m| m.name.eq_ignore_ascii_case(word))
                .ok_or_else(|| format!("{} has no `{word}`", kind.name))?;
            at = m.next.ok_or_else(|| {
                format!(
                    "`{word}` gives {}, and the program doesn't say more about it",
                    if m.gives.is_empty() {
                        "nothing"
                    } else {
                        &m.gives
                    }
                )
            })?;
        }
        Ok(members(&at))
    }

    /// Reads each step against what the program says. Nothing runs. Gives how many members it
    /// could follow, and how many it only knows by name.
    pub fn check(&self, before: &[Step], tool: &Tool) -> Is<(usize, usize)> {
        let (steps, finally) = tool.steps()?;
        let (constants, words) = (self.constants(), self.words());
        let mut kept: BTreeMap<String, Option<ITypeInfo>> = BTreeMap::new();
        let (mut sure, mut known) = (0, 0);
        for step in before.iter().chain(&steps).chain(&finally) {
            let mut at = Some(self.top.clone());
            for (i, link) in step.links.iter().enumerate() {
                if i == 0
                    && let Some(k) = kept.get(&link.name)
                {
                    at = k.clone();
                    continue;
                }
                let last = i + 1 == step.links.len();
                let Some(info) = at.take() else {
                    if !words.contains(&link.name.to_lowercase()) {
                        return Err(format!("no object of this program has `{}`", link.name));
                    }
                    known += 1;
                    continue;
                };
                let kind = members(&info);
                let Some(m) = kind
                    .members
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(&link.name))
                else {
                    let near: Vec<&str> = kind
                        .members
                        .iter()
                        .map(|m| m.name.as_str())
                        .filter(|n| {
                            n.to_lowercase().contains(&link.name.to_lowercase())
                                || link.name.to_lowercase().contains(&n.to_lowercase())
                                || same_letters(n, &link.name)
                        })
                        .take(5)
                        .collect();
                    let near = if near.is_empty() {
                        String::new()
                    } else {
                        format!(". Did you mean {}?", near.join(", "))
                    };
                    return Err(format!("{} has no `{}`{near}", kind.name, link.name));
                };
                sure += 1;
                if last && step.set.is_some() && !m.can_set {
                    return Err(format!("`{}` can't be set", m.name));
                }
                if link.each || m.takes.is_empty() && !link.args.is_empty() {
                    // The items of a collection.
                    let inner = m.next.as_ref().map(|n| members(n).members);
                    at = inner
                        .and_then(|all| all.into_iter().find(|m| m.id == 0 || m.name == "Item"))
                        .and_then(|m| m.next);
                    if m.next.is_none() && m.gives != "object" && m.gives != "anything" {
                        return Err(format!(
                            "`{}` takes nothing and gives {}",
                            m.name,
                            if m.gives.is_empty() {
                                "nothing"
                            } else {
                                &m.gives
                            }
                        ));
                    }
                    continue;
                }
                if link.args.len() > m.takes.len() {
                    return Err(format!(
                        "`{}` takes at most {}: {}",
                        m.name,
                        m.takes.len(),
                        signature(m)
                    ));
                }
                for (n, (name, _)) in link.args.iter().enumerate() {
                    if let Some(name) = name
                        && !m.takes.iter().any(|t| t.name.eq_ignore_ascii_case(name))
                    {
                        return Err(format!("`{}` has no `{name}`: {}", m.name, signature(m)));
                    }
                    let to = name.as_ref().map_or_else(
                        || m.takes.get(n),
                        |name| m.takes.iter().find(|t| t.name.eq_ignore_ascii_case(name)),
                    );
                    let low = to.map(|t| t.name.to_lowercase()).unwrap_or_default();
                    if let Arg::Given(g) = &link.args[n].1
                        && ["filename", "path", "file"]
                            .iter()
                            .any(|f| low.ends_with(f))
                        && !g.contains('.')
                        && !matches!(
                            tool.take(g)?.kind,
                            crate::connection::Kind::File | crate::connection::Kind::NewFile
                        )
                    {
                        return Err(format!(
                            "`{}` takes a file there, so `{g}` has to be a `file` or a `new file`",
                            m.name
                        ));
                    }
                }
                if let Some(t) = m.takes.iter().enumerate().find(|(n, t)| {
                    !t.optional
                        && !(m.can_set && last && step.set.is_some())
                        && *n >= link.args.len()
                        && !link.args.iter().any(|a| {
                            a.0.as_ref()
                                .is_some_and(|a| a.eq_ignore_ascii_case(&t.name))
                        })
                }) {
                    return Err(format!(
                        "`{}` needs `{}`: {}",
                        m.name,
                        t.1.name,
                        signature(m)
                    ));
                }
                at = m.next.clone();
            }
            for a in step.all_args() {
                if let Arg::Name(n) = a
                    && !kept.contains_key(n)
                    && !constants.contains_key(n)
                {
                    return Err(format!(
                        "nothing is called `{n}`: no earlier `let`, and no constant of the program"
                    ));
                }
            }
            if let Some(name) = &step.keep {
                kept.insert(name.clone(), at);
            }
        }
        Ok((sure, known))
    }
}

fn same_letters(a: &str, b: &str) -> bool {
    let sorted = |s: &str| {
        let mut all: Vec<char> = s.to_lowercase().chars().collect();
        all.sort();
        all
    };
    sorted(a) == sorted(b)
}

pub fn signature(m: &Member) -> String {
    let mut s = m.name.clone();
    if !m.takes.is_empty() {
        s += "(";
        for (i, t) in m.takes.iter().enumerate() {
            s += if i > 0 { ", " } else { "" };
            s += &t.name;
            s += if t.optional { "?" } else { "" };
            if t.kind != "anything" {
                s += &format!(": {}", t.kind);
            }
        }
        s += ")";
    } else if m.method {
        s += "()";
    }
    if !m.gives.is_empty() {
        s += &format!(" -> {}", m.gives);
    }
    if m.can_set {
        s += if m.can_read {
            "  [can be set]"
        } else {
            "  [can only be set]"
        };
    }
    s
}

fn constants(lib: &ITypeLib) -> BTreeMap<String, i32> {
    let mut all = BTreeMap::new();
    for i in 0..unsafe { lib.GetTypeInfoCount() } {
        let Ok(info) = (unsafe { lib.GetTypeInfo(i) }) else {
            continue;
        };
        let Some(a) = shape(&info).filter(|a| a.typekind == TKIND_ENUM) else {
            continue;
        };
        for v in 0..u32::from(a.cVars) {
            unsafe {
                let Ok(d) = info.GetVarDesc(v) else { continue };
                if (*d).varkind == VAR_CONST
                    && let Some(value) = (*d).Anonymous.lpvarValue.as_ref()
                    && let Ok(n) = i32::try_from(value)
                {
                    all.insert(title(&info, (*d).memid).0, n);
                }
                info.ReleaseVarDesc(d);
            }
        }
    }
    all
}

// ---------------------------------------------------------------- values

fn missing() -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_ERROR;
        inner.Anonymous.scode = NOT_GIVEN.0;
    }
    v
}

fn to_variant(v: &Value) -> Is<VARIANT> {
    Ok(match v {
        Value::Null => VARIANT::default(),
        Value::Bool(b) => VARIANT::from(*b),
        Value::String(s) => VARIANT::from(BSTR::from(s.as_str())),
        Value::Number(n) => match n.as_i64().and_then(|n| i32::try_from(n).ok()) {
            Some(n) => VARIANT::from(n),
            None => VARIANT::from(n.as_f64().unwrap_or_default()),
        },
        Value::Array(rows) => {
            let wide = rows.first().and_then(Value::as_array).map_or(0, Vec::len);
            let bounds = [rows.len(), wide].map(|n| SAFEARRAYBOUND {
                cElements: n as u32,
                lLbound: 1,
            });
            unsafe {
                let array = SafeArrayCreate(VT_VARIANT, 2, bounds.as_ptr());
                if array.is_null() {
                    return Err("the table is too big".into());
                }
                // Owns the array from here on.
                let mut out = VARIANT::default();
                (*out.Anonymous.Anonymous).vt = VARENUM(VT_ARRAY.0 | VT_VARIANT.0);
                (*out.Anonymous.Anonymous).Anonymous.parray = array;
                for (r, row) in rows.iter().enumerate() {
                    for (c, cell) in row.as_array().into_iter().flatten().enumerate() {
                        let cell = to_variant(cell)?;
                        SafeArrayPutElement(
                            array,
                            [r as i32 + 1, c as i32 + 1].as_ptr(),
                            (&raw const cell).cast(),
                        )
                        .map_err(|e| say(&e))?;
                    }
                }
                out
            }
        }
        Value::Object(_) => return Err("an object can't go into a step".into()),
    })
}

/// Days since the end of 1899, as programs count them.
fn date(days: f64) -> String {
    let seconds = (days * 86400.0).round() as i64;
    let (day, second) = (seconds.div_euclid(86400) - 25569, seconds.rem_euclid(86400));
    // https://howardhinnant.github.io/date_algorithms.html#civil_from_days
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    if second == 0 {
        format!("{y:04}-{m:02}-{d:02}")
    } else {
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
            second / 3600,
            second / 60 % 60,
            second % 60
        )
    }
}

/// `None` for an object, which has no value of its own.
fn to_json(v: &VARIANT) -> Is<Option<Value>> {
    unsafe {
        let inner = &*v.Anonymous.Anonymous;
        let u = &inner.Anonymous;
        Ok(Some(match inner.vt {
            VT_EMPTY | VT_NULL => Value::Null,
            // Word ends its lines the way old Macs did.
            VT_BSTR => Value::from(
                u.bstrVal
                    .to_string()
                    .replace("\r\n", "\n")
                    .replace("\r", "\n"),
            ),
            VT_BOOL => Value::from(u.boolVal.as_bool()),
            VT_DATE => Value::from(date(u.date)),
            VT_CY => number(u.cyVal.int64 as f64 / 10000.0),
            VT_ERROR => Value::from(match u.scode as u32 & 0xFFFF {
                2000 => "#NULL!",
                2007 => "#DIV/0!",
                2015 => "#VALUE!",
                2023 => "#REF!",
                2029 => "#NAME?",
                2036 => "#NUM!",
                2042 => "#N/A",
                _ => "#ERROR",
            }),
            VT_DISPATCH | VT_UNKNOWN => return Ok(None),
            t if t.0 & VT_ARRAY.0 != 0 && t.0 & VT_BYREF.0 == 0 => {
                return table(u.parray).map(Some);
            }
            VT_R4 | VT_R8 | VT_I1 | VT_I2 | VT_I4 | VT_I8 | VT_UI1 | VT_UI2 | VT_UI4 | VT_UI8
            | VT_INT | VT_UINT | VT_DECIMAL => number(f64::try_from(v).map_err(|e| say(&e))?),
            t => {
                return Err(format!(
                    "it gave a kind of value that isn't supported ({})",
                    t.0
                ));
            }
        }))
    }
}

unsafe fn table(array: *mut SAFEARRAY) -> Is<Value> {
    unsafe {
        let e = |e: windows::core::Error| say(&e);
        let sizes = SafeArrayGetDim(array);
        if !(1..=2).contains(&sizes) || SafeArrayGetVartype(array).map_err(e)? != VT_VARIANT {
            return Err("it gave a kind of table that isn't supported".into());
        }
        let range = |d| {
            Ok::<_, String>(
                SafeArrayGetLBound(array, d).map_err(e)?
                    ..=SafeArrayGetUBound(array, d).map_err(e)?,
            )
        };
        let get = |at: &[i32]| {
            let mut v = VARIANT::default();
            SafeArrayGetElement(array, at.as_ptr(), (&raw mut v).cast()).map_err(e)?;
            Ok::<_, String>(to_json(&v)?.unwrap_or(Value::Null))
        };
        if sizes == 1 {
            return range(1)?
                .map(|i| get(&[i]))
                .collect::<Is<Vec<_>>>()
                .map(Value::from);
        }
        let columns = range(2)?;
        range(1)?
            .map(|r| {
                columns
                    .clone()
                    .map(|c| get(&[r, c]))
                    .collect::<Is<Vec<_>>>()
                    .map(Value::from)
            })
            .collect::<Is<Vec<_>>>()
            .map(Value::from)
    }
}

// ---------------------------------------------------------------- calling

/// What went wrong, and whether the program is still there.
struct Failed {
    why: String,
    gone: bool,
    code: HRESULT,
}

impl From<String> for Failed {
    fn from(why: String) -> Self {
        Self {
            why,
            gone: false,
            code: HRESULT(0),
        }
    }
}

type Did<T> = Result<T, Failed>;

/// A busy program says "later". Nothing has happened yet, so asking again is safe.
fn patient<T>(mut f: impl FnMut() -> windows::core::Result<T>) -> windows::core::Result<T> {
    for _ in 0..200 {
        match f() {
            Err(e)
                if e.code() == RPC_E_CALL_REJECTED || e.code() == RPC_E_SERVERCALL_RETRYLATER =>
            {
                thread::sleep(Duration::from_millis(50))
            }
            other => return other,
        }
    }
    f()
}

fn ids(on: &IDispatch, names: &[&str]) -> Did<Vec<i32>> {
    let wide: Vec<HSTRING> = names.iter().map(|n| HSTRING::from(*n)).collect();
    let ptrs: Vec<PCWSTR> = wide.iter().map(|w| PCWSTR(w.as_ptr())).collect();
    let mut out = vec![0; names.len()];
    patient(|| unsafe {
        on.GetIDsOfNames(
            &GUID::zeroed(),
            ptrs.as_ptr(),
            ptrs.len() as u32,
            0,
            out.as_mut_ptr(),
        )
    })
    .map_err(|e| Failed {
        why: if e.code() == NO_NAME {
            format!("it has no `{}`", names.join("` with `"))
        } else {
            say(&e)
        },
        gone: gone(e.code()),
        code: e.code(),
    })?;
    Ok(out)
}

fn gone(code: HRESULT) -> bool {
    code == GONE || code == RPC_E_DISCONNECTED || code == HRESULT(0x8007_06BE_u32 as i32)
}

/// `args` in order; the last `named.len()` of them have names.
fn invoke(
    on: &IDispatch,
    id: i32,
    how: DISPATCH_FLAGS,
    args: &[VARIANT],
    named: &[i32],
) -> Did<VARIANT> {
    let split = args.len() - named.len();
    let mut list: Vec<VARIANT> = args[split..]
        .iter()
        .chain(args[..split].iter().rev())
        .cloned()
        .collect();
    let mut names = named.to_vec();
    if how == DISPATCH_PROPERTYPUT {
        // The new value is the last argument, under this name.
        names = vec![DISPID_PROPERTYPUT];
        list = args.iter().rev().cloned().collect();
    }
    let given = DISPPARAMS {
        rgvarg: list.as_mut_ptr(),
        rgdispidNamedArgs: names.as_mut_ptr(),
        cArgs: list.len() as u32,
        cNamedArgs: names.len() as u32,
    };
    let (mut out, mut said) = (VARIANT::default(), EXCEPINFO::default());
    let done = patient(|| unsafe {
        on.Invoke(
            id,
            &GUID::zeroed(),
            0,
            how,
            &given,
            Some(&mut out),
            Some(&mut said),
            None,
        )
    });
    let text = |b: &mut ManuallyDrop<BSTR>| unsafe { ManuallyDrop::take(b) }.to_string();
    match done {
        Ok(()) => Ok(out),
        Err(e) => {
            let mut why = text(&mut said.bstrDescription).trim().to_string();
            (_, _) = (text(&mut said.bstrSource), text(&mut said.bstrHelpFile));
            if why.is_empty() {
                let code = if e.code() == SAID_WHY {
                    HRESULT(said.scode)
                } else {
                    e.code()
                };
                why = if code == NO_ITEM {
                    "there is nothing with that name or number".into()
                } else if e.code() == SAID_WHY {
                    format!("the program refused, code {:08X}", said.scode)
                } else {
                    say(&e)
                };
            }
            Err(Failed {
                why,
                gone: gone(e.code()),
                code: e.code(),
            })
        }
    }
}

const READ: DISPATCH_FLAGS = DISPATCH_FLAGS(DISPATCH_METHOD.0 | DISPATCH_PROPERTYGET.0);

fn object(v: &VARIANT, after: &str) -> Did<IDispatch> {
    IDispatch::try_from(v)
        .map_err(|_| Failed::from(format!("`{after}` gave no object to go on with")))
}

struct Run<'a> {
    app: &'a IDispatch,
    kept: BTreeMap<String, VARIANT>,
    constants: &'a BTreeMap<String, i32>,
    given: &'a Given,
}

impl Run<'_> {
    fn value(&self, a: &Arg) -> Did<VARIANT> {
        Ok(match a {
            Arg::Given(n) => match self.given.get(n) {
                Some(v) => to_variant(v)?,
                None => missing(),
            },
            Arg::Text(s) => VARIANT::from(BSTR::from(s.as_str())),
            Arg::Number(n) => to_variant(&number(*n))?,
            Arg::Bool(b) => VARIANT::from(*b),
            Arg::Skipped => missing(),
            Arg::Name(n) => match (self.kept.get(n), self.constants.get(n)) {
                (Some(v), _) => v.clone(),
                (_, Some(n)) => VARIANT::from(*n),
                _ => return Err(format!("nothing is called `{n}`").into()),
            },
        })
    }

    fn get(&self, on: &IDispatch, link: &Link) -> Did<VARIANT> {
        let mut args = link
            .args
            .iter()
            .map(|a| Ok((a.0.as_deref(), self.value(&a.1)?)))
            .collect::<Did<Vec<_>>>()?;
        // What wasn't given at the end is left out.
        while args.last().is_some_and(|a| unsafe {
            a.1.Anonymous.Anonymous.vt == VT_ERROR
                && a.1.Anonymous.Anonymous.Anonymous.scode == NOT_GIVEN.0
        }) {
            args.pop();
        }
        let mut names = vec![link.name.as_str()];
        names.extend(args.iter().filter_map(|a| a.0));
        let ids = ids(on, &names)?;
        let values: Vec<VARIANT> = args.into_iter().map(|a| a.1).collect();
        match invoke(on, ids[0], READ, &values, &ids[1..]) {
            // `Worksheets('A')` is short for `Worksheets.Item('A')`.
            Err(e) if e.code == WRONG_COUNT && !values.is_empty() && ids.len() == 1 => {
                let all = object(&invoke(on, ids[0], READ, &[], &[])?, &link.name)?;
                invoke(&all, 0, READ, &values, &[])
            }
            other => other,
        }
    }

    fn follow(&self, mut at: VARIANT, links: &[Link], set: Option<&Arg>) -> Did<Vec<VARIANT>> {
        for (i, link) in links.iter().enumerate() {
            let on = object(
                &at,
                if i == 0 {
                    "the start"
                } else {
                    &links[i - 1].name
                },
            )?;
            let last = i + 1 == links.len();
            let here = |e: Failed| Failed {
                why: format!("`{}`: {}", link.name, e.why),
                ..e
            };
            if last && let Some(to) = set {
                let mut args = link
                    .args
                    .iter()
                    .map(|a| self.value(&a.1))
                    .collect::<Did<Vec<_>>>()?;
                args.push(self.value(to)?);
                let id = ids(&on, &[&link.name]).map_err(here)?[0];
                invoke(&on, id, DISPATCH_PROPERTYPUT, &args, &[]).map_err(here)?;
                return Ok(Vec::new());
            }
            at = self.get(&on, link).map_err(here)?;
            if link.each {
                let mut all = Vec::new();
                for item in items(&at).map_err(here)? {
                    all.extend(self.follow(item, &links[i + 1..], None)?);
                }
                return Ok(all);
            }
        }
        Ok(vec![at])
    }

    /// The answer of a step: `None` if it has none.
    fn step(&mut self, step: &Step) -> Did<Option<Value>> {
        let (start, links) = match self.kept.get(&step.links[0].name) {
            Some(v) => (v.clone(), &step.links[1..]),
            None => (VARIANT::from(self.app.clone()), &step.links[..]),
        };
        let mut found = self.follow(start, links, step.set.as_ref())?;
        if let Some(name) = &step.keep {
            let first = found.pop().filter(|_| found.is_empty());
            self.kept.insert(
                name.clone(),
                first
                    .ok_or_else(|| Failed::from("`let` keeps one thing, not a list".to_string()))?,
            );
            return Ok(None);
        }
        if step.links.iter().any(|l| l.each) {
            return Ok(Some(
                found
                    .iter()
                    .map(|v| Ok(to_json(v)?.unwrap_or(Value::Null)))
                    .collect::<Is<Vec<_>>>()?
                    .into(),
            ));
        }
        Ok(found.first().map(to_json).transpose()?.flatten())
    }
}

/// The items of a collection, as `For Each` finds them.
fn items(of: &VARIANT) -> Did<Vec<VARIANT>> {
    const MOST: usize = 10_000;
    let on = object(of, "it")?;
    let list = invoke(&on, DISPID_NEWENUM, READ, &[], &[]).map_err(|e| {
        if e.gone {
            e
        } else {
            "isn't a list".to_string().into()
        }
    })?;
    let list = IUnknown::try_from(&list)
        .and_then(|l| l.cast::<IEnumVARIANT>())
        .map_err(|e| Failed::from(say(&e)))?;
    let mut all = Vec::new();
    loop {
        let (mut next, mut n) = ([VARIANT::default()], 0);
        let _ = unsafe { list.Next(&mut next, &mut n) };
        if n == 0 {
            return Ok(all);
        }
        if all.len() == MOST {
            return Err(format!("has more than {MOST} items").into());
        }
        all.extend(next);
    }
}

// ---------------------------------------------------------------- the running program

/// A program that we started. It ends when we do, even if we are killed.
struct Own {
    process: HANDLE,
    job: HANDLE,
}

impl Own {
    fn new(pid: u32) -> Option<Self> {
        unsafe {
            let process = OpenProcess(
                PROCESS_TERMINATE | PROCESS_SET_QUOTA | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
            .ok()?;
            let job = CreateJobObjectW(None, PCWSTR::null()).unwrap_or_default();
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            );
            let _ = AssignProcessToJobObject(job, process);
            Some(Self { process, job })
        }
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        unsafe {
            if WaitForSingleObject(self.process, 5000).0 != 0 {
                let _ = TerminateProcess(self.process, 1);
            }
            let _ = CloseHandle(self.process);
            let _ = CloseHandle(self.job);
        }
    }
}

/// The running copies of a program file.
fn running(exe: &str) -> Vec<u32> {
    let file = exe.rsplit('\\').next().unwrap_or(exe);
    let mut all = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return all;
        };
        let mut p = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(list, &mut p).is_ok();
        while more {
            let end = p.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&p.szExeFile[..end]).eq_ignore_ascii_case(file) {
                all.push(p.th32ProcessID);
            }
            more = Process32NextW(list, &mut p).is_ok();
        }
        let _ = CloseHandle(list);
    }
    all
}

/// Macros in files that a program opens for others run unless it is told not to.
const NO_MACROS: i32 = 3;

pub struct App {
    // In this order: first let go of the program, then see it end.
    top: IDispatch,
    own: Option<Own>,
    constants: BTreeMap<String, i32>,
}

impl App {
    pub fn start(object: &Object) -> Is<Self> {
        crate::rules::object(&object.object)?;
        let door = door(&object.object)?;
        let id = GUID::try_from(door.class.trim_matches(['{', '}']))
            .map_err(|_| format!("{} is registered wrongly", door.name))?;
        if object.use_open {
            let mut found: Option<IUnknown> = None;
            unsafe { GetActiveObject(&id, None, &mut found) }
                .map_err(|_| format!("{} isn't open. Open it first", door.name))?;
            let top = found
                .and_then(|f| f.cast().ok())
                .ok_or("it can't be driven")?;
            return Ok(Self::with(top, None, &door));
        }
        let before = door.exe.as_deref().map(running).unwrap_or_default();
        let how = if door.exe.is_some() {
            CLSCTX_LOCAL_SERVER
        } else {
            CLSCTX_INPROC_SERVER
        };
        let top: IDispatch = unsafe { CoCreateInstance(&id, None, how) }
            .map_err(|e| format!("{} didn't start: {}", door.name, say(&e)))?;
        let mut own = None;
        if let Some(exe) = &door.exe {
            let new: Vec<u32> = running(exe)
                .into_iter()
                .filter(|p| !before.contains(p))
                .collect();
            if new.is_empty() {
                return Err(format!(
                    "{} is already open and only runs once, so this would be the person's own window. Close it, or set `use_open` in the file",
                    door.name
                ));
            }
            // With two new ones, one may be the person's.
            own = if new.len() == 1 {
                Own::new(new[0])
            } else {
                None
            };
        }
        let me = Self::with(top, own, &door);
        me.macros(Some(NO_MACROS));
        let steps = object
            .start
            .iter()
            .map(|s| s.parse())
            .collect::<Is<Vec<Step>>>()?;
        let given = Given::new();
        let mut run = Run {
            app: &me.top,
            kept: BTreeMap::new(),
            constants: &me.constants,
            given: &given,
        };
        for (step, text) in steps.iter().zip(&object.start) {
            if let Err(e) = run.step(step) {
                me.quit();
                return Err(format!("at the start, `{text}`: {}", e.why));
            }
        }
        Ok(me)
    }

    fn with(top: IDispatch, own: Option<Own>, door: &Door) -> Self {
        let lib = || unsafe {
            let info = top.GetTypeInfo(0, 0).ok()?;
            let (mut lib, mut n) = (None, 0);
            info.GetContainingTypeLib(&mut lib, &mut n).ok()?;
            lib
        };
        let constants = lib()
            .map(|l| constants(&l))
            .or_else(|| Some(Book::of(door).ok()?.constants()))
            .unwrap_or_default();
        Self {
            top,
            own,
            constants,
        }
    }

    /// Sets how the program treats macros, if it has any, and gives how it was.
    fn macros(&self, to: Option<i32>) -> Option<i32> {
        let id = ids(&self.top, &["AutomationSecurity"]).ok()?[0];
        let was = i32::try_from(&invoke(&self.top, id, READ, &[], &[]).ok()?).ok()?;
        invoke(
            &self.top,
            id,
            DISPATCH_PROPERTYPUT,
            &[VARIANT::from(to?)],
            &[],
        )
        .ok()?;
        Some(was)
    }

    pub fn quit(self) {
        if self.own.is_some()
            && let Ok(id) = ids(&self.top, &["Quit"])
        {
            let _ = invoke(&self.top, id[0], DISPATCH_METHOD, &[], &[]);
        }
    }

    /// Runs a tool. The second is whether the program can be used again.
    pub fn run(&self, tool: &Tool, given: &Given) -> (Is<Value>, bool) {
        let (steps, finally) = match tool.steps() {
            Ok(s) => s,
            Err(e) => return (Err(e), true),
        };
        // If the program shows a question that nobody can see, the only way out is to end it.
        let (done, waiting) = mpsc::channel::<()>();
        let process = self.own.as_ref().map(|o| o.process.0 as usize);
        let seconds = Duration::from_secs(tool.seconds);
        let watch = thread::spawn(move || {
            let late = waiting.recv_timeout(seconds) == Err(mpsc::RecvTimeoutError::Timeout);
            if let Some(p) = process.filter(|_| late) {
                let _ = unsafe { TerminateProcess(HANDLE(p as *mut _), 1) };
            }
            late && process.is_some()
        });
        // The person's own window goes back to how it was.
        let was = if self.own.is_none() {
            self.macros(Some(NO_MACROS))
        } else {
            None
        };
        let mut run = Run {
            app: &self.top,
            kept: BTreeMap::new(),
            constants: &self.constants,
            given,
        };
        let mut result = Ok(None);
        let mut alive = true;
        for (step, text) in steps.iter().zip(&tool.steps) {
            result = run.step(step).map_err(|e| {
                alive &= !e.gone;
                format!("{} (in `{text}`)", e.why)
            });
            if result.is_err() {
                break;
            }
        }
        for (step, text) in finally.iter().zip(&tool.finally) {
            // What was never opened can't be closed.
            let never = |n: &String| {
                steps.iter().any(|s| s.keep.as_ref() == Some(n)) && !run.kept.contains_key(n)
            };
            if !alive || never(&step.links[0].name) {
                continue;
            }
            if let Err(e) = run.step(step) {
                alive &= !e.gone;
                result = result.and(Err(format!("{} (at the end, in `{text}`)", e.why)));
            }
        }
        drop(run);
        if let Some(was) = was {
            self.macros(Some(was));
        }
        drop(done);
        if watch.join().unwrap_or(false) {
            return (
                Err(format!(
                    "the program didn't finish in {} seconds and was closed. It may have been waiting for an answer in a window that nobody sees",
                    tool.seconds
                )),
                false,
            );
        }
        // Many methods say `true` when they have done it.
        let quiet = |v: &Value| v.is_null() || tool.changes && *v == true;
        (
            result.map(|v| {
                v.filter(|v| !quiet(v) || !tool.changes)
                    .unwrap_or_else(|| json!("Done."))
            }),
            alive,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date(1.0), "1899-12-31");
        assert_eq!(date(25569.0), "1970-01-01");
        assert_eq!(date(45351.75), "2024-02-29T18:00:00");
        assert_eq!(date(-1.5), "1899-12-28T12:00:00");
    }

    #[test]
    fn program_files() {
        assert_eq!(
            exe(r#""C:\a b\x.exe" /auto"#).as_deref(),
            Some(r"C:\a b\x.exe")
        );
        assert_eq!(exe(r"C:\a b\X.EXE /auto").as_deref(), Some(r"C:\a b\X.EXE"));
        assert_eq!(exe("x.dll"), None);
    }

    /// Needs Excel and Word: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn macros_are_off() {
        init();
        for name in ["Excel.Application", "Word.Application"] {
            let app = App::start(&Object {
                object: name.into(),
                use_open: false,
                start: Vec::new(),
            })
            .unwrap();
            assert_eq!(
                app.macros(None).or(app.macros(Some(NO_MACROS))),
                Some(NO_MACROS),
                "{name}"
            );
            app.quit();
        }
    }
}

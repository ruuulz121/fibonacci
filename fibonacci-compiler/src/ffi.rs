//! FFI C real para a VM (`fib run`): resolve símbolos dinamicamente com
//! `dlopen`/`dlsym` e chama funções C usando a ABI da plataforma anfitriã.
//!
//! Limitações conhecidas da v0.5.3 na VM:
//! - São suportadas até 6 argumentos por chamada (registradores inteiros).
//! - Numa mesma chamada, os argumentos devem ser todos inteiros/ponteiros ou
//!   todos flutuantes (misturar classes não é suportado).
//! - Funções variádicas aceitam argumentos inteiros/ponteiros/flutuantes
//!   classificados pela assinatura, mas o retorno variádico deve ser inteiro.
//! - Um retorno do tipo `*u8` (ou `*const u8`) é lido como string C terminada
//!   em NUL e convertido para `Texto`.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};

use crate::ast::{Tipo, TipoPrimitivo};
use crate::bytecode::FuncaoExternaInfo;
use crate::vm::Valor;

// No glibc (Linux GNU), dlopen/dlsym ficam na libdl. No musl, fazem parte
// do próprio libc, então não linkamos `dl` para não quebrar o build estático.
#[cfg_attr(all(target_os = "linux", target_env = "gnu"), link(name = "dl"))]
extern "C" {
    fn dlopen(nome: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, simbolo: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

// Shim POSIX dlopen/dlsym/dlerror sobre a API Win32 para que o compilador
// fib (e a VM FFI) também linkem no Windows sem uma camada POSIX extra.
#[cfg(target_os = "windows")]
mod dl_shim_windows {
    use std::ffi::{c_char, c_void};

    type Hmodule = *mut c_void;

    extern "system" {
        fn LoadLibraryA(nome: *const c_char) -> Hmodule;
        fn GetProcAddress(modulo: Hmodule, nome: *const c_char) -> *mut c_void;
    }

    #[no_mangle]
    pub extern "C" fn dlopen(nome: *const c_char, _flags: i32) -> Hmodule {
        unsafe { LoadLibraryA(nome) }
    }

    #[no_mangle]
    pub extern "C" fn dlsym(handle: Hmodule, simbolo: *const c_char) -> *mut c_void {
        unsafe { GetProcAddress(handle, simbolo) }
    }

    #[no_mangle]
    pub extern "C" fn dlerror() -> *const c_char {
        b"dynamic loading error\0".as_ptr() as *const c_char
    }
}

const RTLD_NOW: c_int = 2;

fn rtld_default() -> *mut c_void {
    #[cfg(target_os = "macos")]
    {
        // RTLD_DEFAULT no macOS é (void *)-2.
        (-2isize) as *mut c_void
    }
    #[cfg(not(target_os = "macos"))]
    {
        // RTLD_DEFAULT no Linux/glibc é NULL.
        std::ptr::null_mut()
    }
}

fn biblioteca_padrao(biblioteca: &str) -> Option<&'static str> {
    match biblioteca {
        "C" => {
            #[cfg(target_os = "macos")]
            {
                Some("/usr/lib/libSystem.B.dylib")
            }
            #[cfg(target_os = "linux")]
            {
                Some("libc.so.6")
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            {
                None
            }
        }
        "m" => {
            #[cfg(target_os = "macos")]
            {
                Some("/usr/lib/libSystem.B.dylib")
            }
            #[cfg(target_os = "linux")]
            {
                Some("libm.so.6")
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            {
                None
            }
        }
        _ => None,
    }
}

/// Resultado bruto de uma chamada C antes da conversão para `Valor`.
enum RetornoBruto {
    Int(u64),
    Float(f64),
}

/// Resolvedor/cache de funções C para a VM.
pub struct Ffi {
    cache: HashMap<String, usize>,
}

impl Ffi {
    pub fn novo() -> Self {
        Self { cache: HashMap::new() }
    }

    fn mensagem_dlerror() -> String {
        unsafe {
            let ptr = dlerror();
            if ptr.is_null() {
                "símbolo não encontrado".to_string()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }

    /// Resolve o endereço de `info.nome` na biblioteca declarada.
    fn resolver(&mut self, info: &FuncaoExternaInfo) -> Result<usize, String> {
        let chave = format!("{}::{}", info.biblioteca, info.nome);
        if let Some(endereco) = self.cache.get(&chave) {
            return Ok(*endereco);
        }

        let nome_c = CString::new(info.nome.as_str())
            .map_err(|_| format!("Nome de função externa inválido: '{}'", info.nome))?;

        let endereco = unsafe {
            // 1) Tenta no escopo global do processo (inclui libc/libSystem).
            let mut ptr = dlsym(rtld_default(), nome_c.as_ptr());
            if ptr.is_null() {
                // 2) Tenta abrir a biblioteca declarada explicitamente.
                if let Some(nome_biblioteca) = biblioteca_padrao(&info.biblioteca) {
                    let nome_biblioteca_c = CString::new(nome_biblioteca).unwrap();
                    let handle = dlopen(nome_biblioteca_c.as_ptr(), RTLD_NOW);
                    if !handle.is_null() {
                        ptr = dlsym(handle, nome_c.as_ptr());
                    }
                }
            }
            if ptr.is_null() {
                return Err(format!(
                    "FFI: não foi possível resolver a função C '{}' na biblioteca '{}' ({})",
                    info.nome,
                    info.biblioteca,
                    Self::mensagem_dlerror()
                ));
            }
            ptr as usize
        };

        self.cache.insert(chave, endereco);
        Ok(endereco)
    }

    /// Chama uma função C real de acordo com a assinatura declarada.
    pub fn chamar(&mut self, info: &FuncaoExternaInfo, args: Vec<Valor>) -> Result<Valor, String> {
        let n_fixos = info.parametros.len();
        if info.variadica {
            if args.len() < n_fixos {
                return Err(format!(
                    "FFI: função variádica '{}' espera ao menos {} argumento(s) fixo(s), recebeu {}",
                    info.nome,
                    n_fixos,
                    args.len()
                ));
            }
        } else if args.len() != n_fixos {
            return Err(format!(
                "FFI: função '{}' espera {} argumento(s), recebeu {}",
                info.nome,
                n_fixos,
                args.len()
            ));
        }
        if args.len() > 6 {
            return Err(format!(
                "FFI: função '{}' tem {} argumentos; o limite da VM é 6",
                info.nome,
                args.len()
            ));
        }

        // Classifica os argumentos: flutuante (XMM) ou inteiro/ponteiro (GPR).
        let mut classes_float: Vec<bool> = Vec::with_capacity(args.len());
        for (indice, arg) in args.iter().enumerate() {
            let eh_float = match info.parametros.get(indice) {
                Some(t) => eh_tipo_float(t),
                None => matches!(arg, Valor::Flutuante(_)), // argumento variádico
            };
            classes_float.push(eh_float);
        }
        let todos_int = classes_float.iter().all(|f| !*f);
        let todos_float = classes_float.iter().all(|f| *f);
        if !todos_int && !todos_float {
            return Err(format!(
                "FFI: chamada a '{}' mistura argumentos inteiros/ponteiros e flutuantes; \
                 isso ainda não é suportado na VM (v0.5.3)",
                info.nome
            ));
        }
        if info.variadica && !todos_int {
            return Err(format!(
                "FFI: função variádica '{}' com argumentos flutuantes não é suportada na VM (v0.5.3)",
                info.nome
            ));
        }

        // Para argumentos `Texto` passados a parâmetros ponteiro, cria strings C
        // terminadas em NUL e mantém os buffers vivos durante toda a chamada.
        let mut cstrings: Vec<CString> = Vec::new();
        let mut indice_cstring: Vec<Option<usize>> = Vec::with_capacity(args.len());
        for arg in &args {
            if let Valor::Texto(texto) = arg {
                let c = CString::new(texto.as_str()).map_err(|_| {
                    format!(
                        "FFI: string passada a '{}' contém byte NUL interno",
                        info.nome
                    )
                })?;
                let idx = cstrings.len();
                cstrings.push(c);
                indice_cstring.push(Some(idx));
            } else {
                indice_cstring.push(None);
            }
        }

        let endereco = self.resolver(info)?;
        let retorno_float = eh_tipo_float(&info.retorno);

        if todos_int {
            let mut valores: Vec<u64> = Vec::with_capacity(args.len());
            for (i, arg) in args.iter().enumerate() {
                let bruto = match arg {
                    Valor::Inteiro(n) => *n as u64,
                    Valor::Booleano(b) => *b as u64,
                    Valor::Caractere(c) => *c as u64,
                    Valor::Nulo => 0,
                    Valor::Texto(_) => {
                        let idx = indice_cstring[i].expect("cstring criada");
                        cstrings[idx].as_ptr() as u64
                    }
                    Valor::Flutuante(f) => {
                        if let Some(t) = info.parametros.get(i) {
                            if eh_tipo_float(t) {
                                f.to_bits()
                            } else {
                                return Err(format!(
                                    "FFI: argumento flutuante para parâmetro inteiro em '{}'",
                                    info.nome
                                ));
                            }
                        } else {
                            return Err(format!(
                                "FFI: argumento flutuante inesperado em '{}'",
                                info.nome
                            ));
                        }
                    }
                    _ => {
                        return Err(format!(
                            "FFI: argumento não suportado ({:?}) em chamada a '{}'",
                            arg, info.nome
                        ));
                    }
                };
                valores.push(bruto);
            }

            let bruto = unsafe {
                if info.variadica {
                    if retorno_float {
                        return Err(format!(
                            "FFI: função variádica '{}' com retorno flutuante não é suportada na VM (v0.5.3)",
                            info.nome
                        ));
                    }
                    chamar_variadica_inteiro(endereco, &valores, n_fixos)?
                } else {
                    chamar_inteiro(endereco, &valores, retorno_float)?
                }
            };
            Ok(converter_retorno(&info.retorno, bruto))
        } else {
            // Todos os argumentos são flutuantes (f64).
            let mut valores: Vec<f64> = Vec::with_capacity(args.len());
            for arg in &args {
                match arg {
                    Valor::Flutuante(f) => valores.push(*f),
                    Valor::Inteiro(n) => valores.push(*n as f64),
                    _ => {
                        return Err(format!(
                            "FFI: argumento inválido para parâmetro flutuante em '{}': {:?}",
                            info.nome, arg
                        ));
                    }
                }
            }
            let bruto = unsafe { chamar_float(endereco, &valores, retorno_float)? };
            Ok(converter_retorno(&info.retorno, bruto))
        }
    }
}

fn eh_tipo_float(t: &Tipo) -> bool {
    matches!(t, Tipo::Primitivo(TipoPrimitivo::F32 | TipoPrimitivo::F64))
}

fn converter_retorno(tipo: &Tipo, bruto: RetornoBruto) -> Valor {
    match tipo {
        Tipo::Primitivo(TipoPrimitivo::Unidade) | Tipo::Primitivo(TipoPrimitivo::Nulo) => {
            Valor::Unidade
        }
        Tipo::Primitivo(TipoPrimitivo::F32 | TipoPrimitivo::F64) => match bruto {
            RetornoBruto::Float(f) => Valor::Flutuante(f),
            RetornoBruto::Int(v) => Valor::Flutuante(f64::from_bits(v)),
        },
        Tipo::Primitivo(TipoPrimitivo::Bool) => Valor::Booleano(match bruto {
            RetornoBruto::Int(v) => v != 0,
            RetornoBruto::Float(f) => f != 0.0,
        }),
        Tipo::Primitivo(TipoPrimitivo::Char) => {
            let v = match bruto {
                RetornoBruto::Int(v) => v as u32,
                RetornoBruto::Float(f) => f as u32,
            };
            char::from_u32(v).map(Valor::Caractere).unwrap_or(Valor::Nulo)
        }
        Tipo::Primitivo(TipoPrimitivo::I8) => Valor::Inteiro(extrair_i64(&bruto, 1)),
        Tipo::Primitivo(TipoPrimitivo::I16) => Valor::Inteiro(extrair_i64(&bruto, 2)),
        Tipo::Primitivo(TipoPrimitivo::I32) => Valor::Inteiro(extrair_i64(&bruto, 4)),
        Tipo::Primitivo(TipoPrimitivo::I64) => Valor::Inteiro(extrair_i64(&bruto, 8)),
        Tipo::Primitivo(TipoPrimitivo::U8) => Valor::Inteiro(extrair_u64(&bruto, 1) as i64),
        Tipo::Primitivo(TipoPrimitivo::U16) => Valor::Inteiro(extrair_u64(&bruto, 2) as i64),
        Tipo::Primitivo(TipoPrimitivo::U32) => Valor::Inteiro(extrair_u64(&bruto, 4) as i64),
        Tipo::Primitivo(TipoPrimitivo::U64) => {
            Valor::Inteiro(match bruto {
                RetornoBruto::Int(v) => v as i64,
                RetornoBruto::Float(f) => f as i64,
            })
        }
        Tipo::Primitivo(TipoPrimitivo::String) => converter_pointer_string(&bruto),
        Tipo::Ponteiro(interno) => {
            if matches!(**interno, Tipo::Primitivo(TipoPrimitivo::U8 | TipoPrimitivo::I8 | TipoPrimitivo::Char)) {
                converter_pointer_string(&bruto)
            } else {
                Valor::Inteiro(match bruto {
                    RetornoBruto::Int(v) => v as i64,
                    RetornoBruto::Float(f) => f as i64,
                })
            }
        }
        _ => match bruto {
            RetornoBruto::Int(v) => Valor::Inteiro(v as i64),
            RetornoBruto::Float(f) => Valor::Flutuante(f),
        },
    }
}

fn converter_pointer_string(bruto: &RetornoBruto) -> Valor {
    let endereco = match bruto {
        RetornoBruto::Int(v) => *v,
        RetornoBruto::Float(_) => return Valor::Nulo,
    };
    if endereco == 0 {
        return Valor::Nulo;
    }
    // Segurança: só lê a string se o ponteiro for um endereço de usuário plausível.
    if endereco < 0x1000 {
        return Valor::Inteiro(endereco as i64);
    }
    let texto = unsafe { CStr::from_ptr(endereco as *const c_char) }
        .to_string_lossy()
        .into_owned();
    Valor::Texto(std::sync::Arc::new(texto))
}

fn extrair_i64(bruto: &RetornoBruto, bytes: usize) -> i64 {
    let v = match bruto {
        RetornoBruto::Int(v) => *v,
        RetornoBruto::Float(f) => *f as i64 as u64,
    };
    match bytes {
        1 => (v as i8) as i64,
        2 => (v as i16) as i64,
        4 => (v as i32) as i64,
        _ => v as i64,
    }
}

fn extrair_u64(bruto: &RetornoBruto, bytes: usize) -> u64 {
    let v = match bruto {
        RetornoBruto::Int(v) => *v,
        RetornoBruto::Float(f) => *f as u64,
    };
    match bytes {
        1 => v & 0xFF,
        2 => v & 0xFFFF,
        4 => v & 0xFFFF_FFFF,
        _ => v,
    }
}

// --------- Despacho por aridade (até 6 argumentos) ---------

unsafe fn chamar_inteiro(
    endereco: usize,
    a: &[u64],
    retorno_float: bool,
) -> Result<RetornoBruto, String> {
    let resultado = match a.len() {
        0 => {
            if retorno_float {
                let f: unsafe extern "C" fn() -> f64 = std::mem::transmute(endereco);
                RetornoBruto::Float(f())
            } else {
                let f: unsafe extern "C" fn() -> u64 = std::mem::transmute(endereco);
                RetornoBruto::Int(f())
            }
        }
        1 => {
            if retorno_float {
                let f: unsafe extern "C" fn(u64) -> f64 = std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0]))
            } else {
                let f: unsafe extern "C" fn(u64) -> u64 = std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0]))
            }
        }
        2 => {
            if retorno_float {
                let f: unsafe extern "C" fn(u64, u64) -> f64 = std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1]))
            } else {
                let f: unsafe extern "C" fn(u64, u64) -> u64 = std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1]))
            }
        }
        3 => {
            if retorno_float {
                let f: unsafe extern "C" fn(u64, u64, u64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2]))
            } else {
                let f: unsafe extern "C" fn(u64, u64, u64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2]))
            }
        }
        4 => {
            if retorno_float {
                let f: unsafe extern "C" fn(u64, u64, u64, u64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2], a[3]))
            } else {
                let f: unsafe extern "C" fn(u64, u64, u64, u64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2], a[3]))
            }
        }
        5 => {
            if retorno_float {
                let f: unsafe extern "C" fn(u64, u64, u64, u64, u64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2], a[3], a[4]))
            } else {
                let f: unsafe extern "C" fn(u64, u64, u64, u64, u64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2], a[3], a[4]))
            }
        }
        6 => {
            if retorno_float {
                let f: unsafe extern "C" fn(u64, u64, u64, u64, u64, u64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2], a[3], a[4], a[5]))
            } else {
                let f: unsafe extern "C" fn(u64, u64, u64, u64, u64, u64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2], a[3], a[4], a[5]))
            }
        }
        n => {
            return Err(format!(
                "FFI: {} argumentos inteiros excedem o limite de 6 da VM",
                n
            ));
        }
    };
    Ok(resultado)
}

/// Chama função variádica com argumentos inteiros/ponteiros.
/// `fixos` é o número de parâmetros fixos (1..=6); o total de argumentos é
/// `a.len()` (fixos + variádicos), limitado a 6 registradores.
unsafe fn chamar_variadica_inteiro(
    endereco: usize,
    a: &[u64],
    fixos: usize,
) -> Result<RetornoBruto, String> {
    // Reimplementação explícita para cada contagem de fixos.
    let v = match fixos {
        1 => {
            let f: unsafe extern "C" fn(u64, ...) -> u64 = std::mem::transmute(endereco);
            match a.len() {
                1 => f(a[0]),
                2 => f(a[0], a[1]),
                3 => f(a[0], a[1], a[2]),
                4 => f(a[0], a[1], a[2], a[3]),
                5 => f(a[0], a[1], a[2], a[3], a[4]),
                6 => f(a[0], a[1], a[2], a[3], a[4], a[5]),
                _ => return Err("FFI: argumentos variádicos excedem o limite de 6".to_string()),
            }
        }
        2 => {
            let f: unsafe extern "C" fn(u64, u64, ...) -> u64 = std::mem::transmute(endereco);
            match a.len() {
                2 => f(a[0], a[1]),
                3 => f(a[0], a[1], a[2]),
                4 => f(a[0], a[1], a[2], a[3]),
                5 => f(a[0], a[1], a[2], a[3], a[4]),
                6 => f(a[0], a[1], a[2], a[3], a[4], a[5]),
                _ => return Err("FFI: argumentos variádicos excedem o limite de 6".to_string()),
            }
        }
        3 => {
            let f: unsafe extern "C" fn(u64, u64, u64, ...) -> u64 =
                std::mem::transmute(endereco);
            match a.len() {
                3 => f(a[0], a[1], a[2]),
                4 => f(a[0], a[1], a[2], a[3]),
                5 => f(a[0], a[1], a[2], a[3], a[4]),
                6 => f(a[0], a[1], a[2], a[3], a[4], a[5]),
                _ => return Err("FFI: argumentos variádicos excedem o limite de 6".to_string()),
            }
        }
        4 => {
            let f: unsafe extern "C" fn(u64, u64, u64, u64, ...) -> u64 =
                std::mem::transmute(endereco);
            match a.len() {
                4 => f(a[0], a[1], a[2], a[3]),
                5 => f(a[0], a[1], a[2], a[3], a[4]),
                6 => f(a[0], a[1], a[2], a[3], a[4], a[5]),
                _ => return Err("FFI: argumentos variádicos excedem o limite de 6".to_string()),
            }
        }
        5 => {
            let f: unsafe extern "C" fn(u64, u64, u64, u64, u64, ...) -> u64 =
                std::mem::transmute(endereco);
            match a.len() {
                5 => f(a[0], a[1], a[2], a[3], a[4]),
                6 => f(a[0], a[1], a[2], a[3], a[4], a[5]),
                _ => return Err("FFI: argumentos variádicos excedem o limite de 6".to_string()),
            }
        }
        6 => {
            let f: unsafe extern "C" fn(u64, u64, u64, u64, u64, u64, ...) -> u64 =
                std::mem::transmute(endereco);
            match a.len() {
                6 => f(a[0], a[1], a[2], a[3], a[4], a[5]),
                _ => return Err("FFI: argumentos variádicos excedem o limite de 6".to_string()),
            }
        }
        _ => {
            return Err(format!(
                "FFI: {} parâmetros fixos não são suportados (limite: 1 a 6)",
                fixos
            ));
        }
    };
    Ok(RetornoBruto::Int(v))
}

unsafe fn chamar_float(
    endereco: usize,
    args: &[f64],
    retorno_float: bool,
) -> Result<RetornoBruto, String> {
    let a = args;
    let r = match a.len() {
        0 => {
            if retorno_float {
                let f: unsafe extern "C" fn() -> f64 = std::mem::transmute(endereco);
                RetornoBruto::Float(f())
            } else {
                let f: unsafe extern "C" fn() -> u64 = std::mem::transmute(endereco);
                RetornoBruto::Int(f())
            }
        }
        1 => {
            if retorno_float {
                let f: unsafe extern "C" fn(f64) -> f64 = std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0]))
            } else {
                let f: unsafe extern "C" fn(f64) -> u64 = std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0]))
            }
        }
        2 => {
            if retorno_float {
                let f: unsafe extern "C" fn(f64, f64) -> f64 = std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1]))
            } else {
                let f: unsafe extern "C" fn(f64, f64) -> u64 = std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1]))
            }
        }
        3 => {
            if retorno_float {
                let f: unsafe extern "C" fn(f64, f64, f64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2]))
            } else {
                let f: unsafe extern "C" fn(f64, f64, f64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2]))
            }
        }
        4 => {
            if retorno_float {
                let f: unsafe extern "C" fn(f64, f64, f64, f64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2], a[3]))
            } else {
                let f: unsafe extern "C" fn(f64, f64, f64, f64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2], a[3]))
            }
        }
        5 => {
            if retorno_float {
                let f: unsafe extern "C" fn(f64, f64, f64, f64, f64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2], a[3], a[4]))
            } else {
                let f: unsafe extern "C" fn(f64, f64, f64, f64, f64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2], a[3], a[4]))
            }
        }
        6 => {
            if retorno_float {
                let f: unsafe extern "C" fn(f64, f64, f64, f64, f64, f64) -> f64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Float(f(a[0], a[1], a[2], a[3], a[4], a[5]))
            } else {
                let f: unsafe extern "C" fn(f64, f64, f64, f64, f64, f64) -> u64 =
                    std::mem::transmute(endereco);
                RetornoBruto::Int(f(a[0], a[1], a[2], a[3], a[4], a[5]))
            }
        }
        n => {
            return Err(format!(
                "FFI: {} argumentos flutuantes excedem o limite de 6 da VM",
                n
            ));
        }
    };
    Ok(r)
}

// --------- Bindings Cocoa / Objective-C runtime (apenas macOS) ---------

/// `objc_msgSend`: envia uma mensagem a um objeto Objective-C.
/// Signatura simplificada: retorna u64 (ID do objeto ou valor escalar).
#[cfg(target_os = "macos")]
extern "C" {
    fn objc_msgSend(receptor: *mut c_void, seletor: *mut c_void, ...) -> u64;
}

/// `objc_getClass`: obtém a classe Objective-C pelo nome.
#[cfg(target_os = "macos")]
extern "C" {
    fn objc_getClass(nome: *const c_char) -> *mut c_void;
}

/// `sel_registerName`: registra um seletor Objective-C pelo nome.
#[cfg(target_os = "macos")]
extern "C" {
    fn sel_registerName(nome: *const c_char) -> *mut c_void;
}

/// Constantes para estilo de janela NSWindow.
#[cfg(target_os = "macos")]
pub const NS_WINDOW_STYLE_MASK_TITLED: u64 = 1 << 0;
#[cfg(target_os = "macos")]
pub const NS_WINDOW_STYLE_MASK_CLOSABLE: u64 = 1 << 1;
#[cfg(target_os = "macos")]
pub const NS_WINDOW_STYLE_MASK_MINIATURIZABLE: u64 = 1 << 2;
#[cfg(target_os = "macos")]
pub const NS_WINDOW_STYLE_MASK_RESIZABLE: u64 = 1 << 3;

#[cfg(target_os = "macos")]
fn ns_string(nome: &str) -> *mut c_void {
    unsafe {
        let nome_c = CString::new(nome).unwrap();
        let classe = objc_getClass(b"NSString\0".as_ptr() as *const c_char);
        let seletor = sel_registerName(b"stringWithUTF8String:\0".as_ptr() as *const c_char);
        objc_msgSend(classe as *mut c_void, seletor, nome_c.as_ptr() as u64) as *mut c_void
    }
}

#[cfg(target_os = "macos")]
fn ns_app_shared() -> *mut c_void {
    unsafe {
        let classe = objc_getClass(b"NSApplication\0".as_ptr() as *const c_char);
        let seletor = sel_registerName(b"sharedApplication\0".as_ptr() as *const c_char);
        objc_msgSend(classe as *mut c_void, seletor) as *mut c_void
    }
}

#[cfg(target_os = "macos")]
fn ns_window_alloc() -> *mut c_void {
    unsafe {
        let classe = objc_getClass(b"NSWindow\0".as_ptr() as *const c_char);
        let seletor = sel_registerName(b"alloc\0".as_ptr() as *const c_char);
        objc_msgSend(classe as *mut c_void, seletor) as *mut c_void
    }
}

#[cfg(target_os = "macos")]
fn ns_window_init_with_rect(
    janela: *mut c_void,
    x: f64,
    y: f64,
    largura: f64,
    altura: f64,
    estilo: u64,
) -> *mut c_void {
    unsafe {
        let seletor = sel_registerName(
            b"initWithContentRect:styleMask:backing:defer:\0".as_ptr() as *const c_char,
        );
        // NSRectMake(x, y, largura, altura)
        let rect = [x, y, largura, altura];
        let backing = 2u64; // NSBackingStoreBuffered
        let defer_ = 0u64; // false
        objc_msgSend(
            janela as *mut c_void,
            seletor,
            rect.as_ptr() as u64,
            estilo,
            backing,
            defer_,
        ) as *mut c_void
    }
}

#[cfg(target_os = "macos")]
fn ns_window_set_title(janela: *mut c_void, titulo: *mut c_void) {
    unsafe {
        let seletor = sel_registerName(b"setTitle:\0".as_ptr() as *const c_char);
        objc_msgSend(janela as *mut c_void, seletor, titulo as u64) as *mut c_void;
    }
}

#[cfg(target_os = "macos")]
fn ns_window_make_key_and_order_front(janela: *mut c_void) {
    unsafe {
        let seletor = sel_registerName(b"makeKeyAndOrderFront:\0".as_ptr() as *const c_char);
        objc_msgSend(janela as *mut c_void, seletor, 0);
    }
}

#[cfg(target_os = "macos")]
fn ns_app_run_loop(aplicacao: *mut c_void) {
    unsafe {
        let seletor = sel_registerName(b"run\0".as_ptr() as *const c_char);
        objc_msgSend(aplicacao as *mut c_void, seletor);
    }
}

#[cfg(target_os = "macos")]
fn ns_app_stop(aplicacao: *mut c_void, codigo: i32) {
    unsafe {
        let seletor = sel_registerName(b"stop:\0".as_ptr() as *const c_char);
        objc_msgSend(aplicacao as *mut c_void, seletor, codigo as u64);
    }
}

impl Default for Ffi {
    fn default() -> Self {
        Self::novo()
    }
}

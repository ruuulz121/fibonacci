//! Interface de linha de comando da linguagem fibonacci.
//! Comandos: run, build, test, fmt, new, add, install.

use std::env;
use std::fs;
use std::path::Path;
use std::process;

use crate::formatter;
use crate::modulos::{self, OpcoesCache};
use crate::native_backend::FormatoObjeto;
use crate::package_manager;

/// Comando disponível na CLI.
pub enum Comando {
    Executar { arquivo: String, usar_cache: bool },
    Compilar { arquivo: String, saida: Option<String>, usar_cache: bool },
    CompilarNativo { arquivo: String, saida: Option<String>, alvo: String, usar_cache: bool },
    Testar { caminho: Option<String> },
    Formatar { arquivos: Vec<String>, verificar: bool },
    NovoProjeto { nome: String, diretorio: Option<String> },
    AdicionarDep { pacote: String, versao: Option<String> },
    InstalarDeps { manifesto: Option<String> },
}

pub struct Cli;

impl Cli {
    /// Lê os argumentos do programa e retorna o comando a ser executado.
    pub fn parse() -> Comando {
        let args: Vec<String> = env::args().collect();

        if args.len() < 2 {
            Self::imprime_ajuda();
            process::exit(0);
        }

        match args[1].as_str() {
            "run" => {
                if args.len() < 3 {
                    eprintln!("Erro: informe o arquivo-fonte para executar.");
                    eprintln!("Uso: fib run <arquivo.fib> [--no-cache]");
                    process::exit(1);
                }
                let usar_cache = !args.iter().skip(3).any(|a| a == "--no-cache");
                Comando::Executar { arquivo: args[2].clone(), usar_cache }
            }
            "build" => {
                let mut arquivo = None;
                let mut saida = None;
                let mut usar_cache = true;
                let mut i = 2;
                while i < args.len() {
                    match args[i].as_str() {
                        "--output" | "-o" => {
                            i += 1;
                            saida = Some(args[i].clone());
                        }
                        "--no-cache" => usar_cache = false,
                        _ if args[i].starts_with("--") => {
                            eprintln!("Erro: flag desconhecida {}", args[i]);
                            process::exit(1);
                        }
                        _ => arquivo = Some(args[i].clone()),
                    }
                    i += 1;
                }
                let arquivo = arquivo.expect("Informe o arquivo-fonte para compilar.");
                Comando::Compilar { arquivo, saida, usar_cache }
            }
            "build-native" => {
                let mut arquivo = None;
                let mut saida = None;
                let mut alvo = "x86_64-linux".to_string();
                let mut usar_cache = true;
                let mut i = 2;
                while i < args.len() {
                    match args[i].as_str() {
                        "--output" | "-o" => {
                            i += 1;
                            saida = Some(args[i].clone());
                        }
                        "--target" | "-t" => {
                            i += 1;
                            alvo = args[i].clone();
                        }
                        "--no-cache" => usar_cache = false,
                        _ if args[i].starts_with("--") => {
                            eprintln!("Erro: flag desconhecida {}", args[i]);
                            process::exit(1);
                        }
                        _ => arquivo = Some(args[i].clone()),
                    }
                    i += 1;
                }
                let arquivo = arquivo.expect("Informe o arquivo-fonte para compilar nativo.");
                Comando::CompilarNativo { arquivo, saida, alvo, usar_cache }
            }
            "test" => {
                let caminho = args.get(2).cloned();
                Comando::Testar { caminho }
            }
            "fmt" => {
                let mut arquivos = Vec::new();
                let mut verificar = false;
                let mut i = 2;
                while i < args.len() {
                    match args[i].as_str() {
                        "--check" => verificar = true,
                        _ => arquivos.push(args[i].clone()),
                    }
                    i += 1;
                }
                if arquivos.is_empty() {
                    arquivos.push(".".to_string());
                }
                Comando::Formatar { arquivos, verificar }
            }
            "new" => {
                if args.len() < 3 {
                    eprintln!("Erro: informe o nome do projeto.");
                    eprintln!("Uso: fib new <nome> [diretorio]");
                    process::exit(1);
                }
                let nome = args[2].clone();
                let diretorio = args.get(3).cloned();
                Comando::NovoProjeto { nome, diretorio }
            }
            "add" => {
                if args.len() < 3 {
                    eprintln!("Erro: informe o pacote para adicionar.");
                    eprintln!("Uso: fib add <pacote> [versao]");
                    process::exit(1);
                }
                let pacote = args[2].clone();
                let versao = args.get(3).cloned();
                Comando::AdicionarDep { pacote, versao }
            }
            "install" => {
                let manifesto = args.get(2).cloned();
                Comando::InstalarDeps { manifesto }
            }
            _ => {
                eprintln!("Erro: comando desconhecido '{}'", args[1]);
                Self::imprime_ajuda();
                process::exit(1);
            }
        }
    }

    /// Executa o comando resolvido.
    pub fn executar(comando: Comando) {
        match comando {
            Comando::Executar { arquivo, usar_cache } => {
                if let Err(e) = Self::cmd_executar(&arquivo, usar_cache) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
            Comando::Compilar { arquivo, saida, usar_cache } => {
                if let Err(e) = Self::cmd_compilar(&arquivo, saida, usar_cache) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
            Comando::CompilarNativo { arquivo, saida, alvo, usar_cache } => {
                if let Err(e) = Self::cmd_compilar_nativo(&arquivo, saida.as_deref(), &alvo, usar_cache) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
            Comando::Testar { caminho } => {
                if let Err(e) = Self::cmd_testar(caminho.as_deref()) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
            Comando::Formatar { arquivos, verificar } => {
                if let Err(e) = Self::cmd_formatar(&arquivos, verificar) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
            Comando::NovoProjeto { nome, diretorio } => {
                if let Err(e) = Self::cmd_novo_projeto(&nome, diretorio.as_deref()) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
            Comando::AdicionarDep { pacote, versao } => {
                if let Err(e) = package_manager::adicionar_dependencia(&pacote, versao.as_deref()) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
            Comando::InstalarDeps { manifesto } => {
                if let Err(e) = package_manager::instalar_dependencias(manifesto.as_deref()) {
                    eprintln!("Erro: {}", e);
                    process::exit(1);
                }
            }
        }
    }

    fn imprime_ajuda() {
        println!("fib — ferramenta da linguagem fibonacci");
        println!();
        println!("Uso: fib <comando> [argumentos]");
        println!();
        println!("Comandos:");
        println!("  run <arquivo.fib> [--no-cache]           Executa um programa-fonte (com módulos)");
        println!("  build <arquivo.fib> [-o <saida>] [--no-cache]  Compila para bytecode");
        println!("  build-native <arquivo.fib> [-o <saida>] [-t <alvo>] [--no-cache]");
        println!("                                            Compila nativo (x86_64-linux, x86_64-macos, x86_64-windows)");
        println!("  test [caminho]              Executa testes do pacote");
        println!("  fmt [arquivos...] [--check] Formata código-fonte");
        println!("  new <nome> [diretorio]      Cria um novo projeto");
        println!("  add <pacote> [versao]       Adiciona dependência ao manifesto");
        println!("  install [manifesto]         Instala dependências");
    }

    // --------- Implementação dos comandos ---------

    fn cmd_executar(arquivo: &str, usar_cache: bool) -> Result<(), String> {
        let programa = modulos::carregar_programa(
            Path::new(arquivo),
            &OpcoesCache { usar_cache },
        )?;
        let declaracoes = &programa.declaracoes;

        let mut verificador = crate::type_checker::TypeChecker::novo();
        verificador.verificar(declaracoes).map_err(|e| format!("Erro de tipo: {}", e))?;

        let mut comp = crate::compiler::Compilador::novo();
        let chunk = comp.compilar(declaracoes).map_err(|e| format!("Erro de compilação: {}", e))?;

        let mut maquina = crate::vm::VM::novo();
        maquina.executar(&chunk).map_err(|e| format!("Erro em tempo de execução: {}", e))?;

        Ok(())
    }

    fn cmd_compilar(arquivo: &str, saida: Option<String>, usar_cache: bool) -> Result<(), String> {
        let programa = modulos::carregar_programa(
            Path::new(arquivo),
            &OpcoesCache { usar_cache },
        )?;
        let declaracoes = &programa.declaracoes;

        let saida_nome = saida.unwrap_or_else(|| {
            let base = Path::new(arquivo)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("programa");
            format!("{}.fibc", base)
        });

        let caminho_saida = Path::new(&saida_nome);
        let reutilizado = usar_cache
            && modulos::artefato_valido(caminho_saida, programa.fingerprint, "bytecode");
        if reutilizado {
            println!(
                "Compilação incremental: artefato reutilizado ({} módulo(s) em cache)",
                programa.modulos.len()
            );
            return Ok(());
        }

        let mut verificador = crate::type_checker::TypeChecker::novo();
        verificador.verificar(declaracoes).map_err(|e| format!("Erro de tipo: {}", e))?;

        let mut comp = crate::compiler::Compilador::novo();
        let chunk = comp.compilar(declaracoes).map_err(|e| format!("Erro de compilação: {}", e))?;

        let mut saida_bytes = Vec::new();
        saida_bytes.extend_from_slice(b"FIB1"); // magic
        for byte in &chunk.codigo {
            saida_bytes.push(*byte);
        }

        fs::write(&saida_nome, &saida_bytes)
            .map_err(|e| format!("Não foi possível gravar '{}': {}", saida_nome, e))?;
        modulos::marcar_artefato(caminho_saida, programa.fingerprint, "bytecode");

        println!(
            "Compilado com sucesso: {} ({} bytes) — {} módulo(s): {} recompilado(s), {} em cache",
            saida_nome, saida_bytes.len(), programa.modulos.len(),
            programa.recompilados, programa.em_cache
        );
        Ok(())
    }

    fn cmd_compilar_nativo(arquivo: &str, saida: Option<&str>, alvo: &str, usar_cache: bool) -> Result<(), String> {
        // Validar alvo suportado e mapear para o formato de objeto.
        let formato = match alvo {
            "x86_64-linux" => FormatoObjeto::Elf64,
            "x86_64-macos" => FormatoObjeto::Macho64,
            "x86_64-windows" => FormatoObjeto::Pe64,
            _ => {
                return Err(format!(
                    "Alvo '{}' não suportado. Use: x86_64-linux, x86_64-macos, x86_64-windows",
                    alvo
                ))
            }
        };

        // Carrega o arquivo de entrada e todos os módulos importados.
        let programa = modulos::carregar_programa(
            Path::new(arquivo),
            &OpcoesCache { usar_cache },
        )?;

        // Determinar nome do arquivo de saída.
        let saida_nome = saida.unwrap_or_else(|| {
            Path::new(arquivo)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("programa")
        });
        let caminho_saida = Path::new(&saida_nome);
        let reutilizado = usar_cache
            && modulos::artefato_valido(caminho_saida, programa.fingerprint, alvo);
        if reutilizado {
            println!(
                "Compilação incremental: artefato nativo reutilizado ({} módulo(s) em cache)",
                programa.modulos.len()
            );
            return Ok(());
        }

        // Pipeline: tipos → gerador nativo (mesma AST achatada da VM).
        let declaracoes = &programa.declaracoes;
        let mut verificador = crate::type_checker::TypeChecker::novo();
        verificador.verificar(declaracoes).map_err(|e| format!("Erro de tipo: {}", e))?;

        // Gerar código nativo: compila todas as funções internas e
        // externas numa passagem única (layout dos segmentos, fixups e
        // formato de objeto são resolvidos dentro do próprio gerador).
        let mut codegen = crate::native_codegen::NativeCodegen::com_formato(formato);
        codegen.compilar_programa(formato, declaracoes)?;

        // Emitir binário nativo no formato do alvo.
        codegen.gravar_nativo(formato, &saida_nome, "main")?;
        modulos::marcar_artefato(caminho_saida, programa.fingerprint, alvo);

        let tamanho = std::fs::metadata(&saida_nome).map(|m| m.len()).unwrap_or(0);
        println!(
            "Compilado nativo para {}: {} ({} bytes) — {} módulo(s): {} recompilado(s), {} em cache",
            alvo, saida_nome, tamanho, programa.modulos.len(),
            programa.recompilados, programa.em_cache
        );
        Ok(())
    }

    fn cmd_testar(caminho: Option<&str>) -> Result<(), String> {
        let caminho = caminho.unwrap_or(".");
        let manifesto = Path::new(caminho).join("lume.toml");
        if manifesto.exists() {
            println!("Rodando testes do pacote em '{}'...", caminho);
            let testes_dir = Path::new(caminho).join("testes");
            if testes_dir.is_dir() {
                for entry in fs::read_dir(&testes_dir).map_err(|e| e.to_string())? {
                    let entry = entry.map_err(|e| e.to_string())?;
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("fib") {
                        println!("  Executando {}...", path.display());
                        Self::cmd_executar(&path.to_string_lossy(), true)?;
                    }
                }
            }
            Ok(())
        } else {
            Self::cmd_executar(caminho, true)
        }
    }

    fn cmd_formatar(arquivos: &[String], verificar: bool) -> Result<(), String> {
        for arquivo in arquivos {
            let caminho = Path::new(arquivo);
            if caminho.is_dir() {
                Self::formatar_diretorio(caminho, verificar)?;
            } else if caminho.is_file() {
                Self::formatar_arquivo(caminho, verificar)?;
            } else {
                return Err(format!("Caminho não encontrado: {}", arquivo));
            }
        }
        Ok(())
    }

    fn formatar_diretorio(diretorio: &Path, verificar: bool) -> Result<(), String> {
        for entry in fs::read_dir(diretorio).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("fib") {
                Self::formatar_arquivo(&path, verificar)?;
            }
        }
        Ok(())
    }

    fn formatar_arquivo(caminho: &Path, verificar: bool) -> Result<(), String> {
        let codigo = fs::read_to_string(caminho).map_err(|e| e.to_string())?;
        let formatado = formatter::formatar(&codigo);

        if verificar {
            if codigo != formatado {
                return Err(format!("Arquivo não está formatado: {}", caminho.display()));
            }
            println!("OK: {}", caminho.display());
        } else {
            fs::write(caminho, &formatado).map_err(|e| e.to_string())?;
            println!("Formatado: {}", caminho.display());
        }
        Ok(())
    }

    fn cmd_novo_projeto(nome: &str, diretorio: Option<&str>) -> Result<(), String> {
        let raiz = match diretorio {
            Some(d) => Path::new(d).join(nome),
            None => Path::new(nome).to_path_buf(),
        };

        if raiz.exists() {
            return Err(format!("Diretório já existe: {}", raiz.display()));
        }

        fs::create_dir_all(raiz.join("src")).map_err(|e| e.to_string())?;
        fs::create_dir_all(raiz.join("testes")).map_err(|e| e.to_string())?;

        let manifesto = format!(
            r#"[package]
nome = "{}"
versao = "0.1.0"

[dependencias]
"#,
            nome
        );
        fs::write(raiz.join("lume.toml"), manifesto).map_err(|e| e.to_string())?;

        let main_fib = format!(
            r#"package {};

fn main() -> Unit {{
    print("Olá, mundo!\n");
}}
"#,
            nome
        );
        fs::write(raiz.join("src").join("main.fib"), main_fib).map_err(|e| e.to_string())?;

        println!("Projeto '{}' criado em '{}'", nome, raiz.display());
        Ok(())
    }
}

mod builtins;
mod capturas;
mod cli;
mod formatter;
mod lexer;
mod ast;
mod parser;
mod type_checker;
mod bytecode;
mod compiler;
mod vm;
mod ffi;
mod package_manager;
mod gc;
mod native_asm;
mod native_codegen;
mod native_backend;
mod serializacao_ast;
mod modulos;

use std::process;

fn main() {
    let comando = cli::Cli::parse();
    cli::Cli::executar(comando);
    // O processo é encerrado dentro dos comandos em caso de erro.
    process::exit(0);
}

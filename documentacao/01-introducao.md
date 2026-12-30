# 1. Introdução

## 1.1 O que é fibonacci

**fibonacci** é uma linguagem de programação estaticamente tipada, compilada para bytecode, multiparadigma, projetada para desenvolver **aplicações e sistemas de grande porte**. Seu foco está em legibilidade, segurança, desempenho previsível, manutenção de longo prazo e boa experiência com ferramentas.

O nome foi escolhido por ser curto, memorável e fácil de digitar, além de evocar a ideia de crescimento estruturado — adequado a sistemas que evoluem ao longo de anos com muitas contribuições.

## 1.2 Propósito

Criar uma linguagem que:

- Detecte erros em tempo de compilação, não em produção.
- Seja fácil de ler e revisar em pull requests (leitura antes de escrita).
- Tenha um modelo de concorrência simples e seguro (corrotinas + canais).
- Trate erros de forma explícita e verificável pelo compilador.
- Seja interoperável com o vasto ecossistema de bibliotecas C.
- Vem com ferramentas integradas: executar, compilar, testar, formatar e gerenciar dependências.

## 1.3 Filosofia de design

| Princípio | Descrição |
|-----------|-----------|
| **Leitura antes de escrita** | Código é lido muito mais vezes do que escrito. Sintaxe verbosa apenas quando adiciona clareza real. |
| **Um jeito óbvio de fazer cada coisa** | Evitar múltiplas sintaxes para o mesmo propósito. |
| **Falhas explícitas e locais** | Erros são valores, não saltos ocultos no fluxo de controle. |
| **Dependências explícitas** | Tudo o que um arquivo precisa é declarado via `import`; nenhuma mágica de escopo global. |
| **Segurança por padrão** | Código seguro é o padrão; fronteiras com C são explícitas em declarações `extern "C"`. |
| **Ferramentas são parte da linguagem** | O compilador vem com formatador, testador e gerenciador de pacotes integrados. |

## 1.4 Não objetivos

- Não substituir C/C++ em kernels ou sistemas embarcados de hard real-time na versão 1.0 (o garbage collector introduz pausas imprevisíveis).
- Não ter herança de implementação de classes; favorecemos **composição** (structs + traits).
- Não ter tipagem dinâmica ou gradual; a tipagem é estática.
- Não ter exceções implícitas ou não verificadas; todo erro possível é refletido no tipo (`Result`, `Option`).
- Não ser primariamente uma linguagem de script de embutição.

## 1.5 Comparação com linguagens conhecidas

| Característica | fibonacci | Go | Rust | Swift / Kotlin | C# |
|---|---|---|---|---|---|
| Tipagem | Estática + inferência local | Estática + inferência limitada | Estática + inferência | Estática + inferência | Estática + inferência |
| Memória | GC (tracing) | GC | Ownership | ARC / GC | GC |
| Execução | Bytecode VM | Binário nativo | Binário nativo | JVM / LLVM / Native | CLR |
| Concorrência | Corrotinas + canais | Goroutines + canais | Threads async/await | Corrotinas / Structured | async/await |
| Erros | `Result` + `?` (explícito) | `error` valor (explícito) | `Result` + `?` | Exceções / `Result` | Exceções |
| Herança de classe | Não | Não | Não | Sim | Sim |
| FFI C | Sim (`extern "C"`) | Sim (cgo) | Sim | Sim | Sim (P/Invoke) |

fibonacci ocupa um ponto médio deliberado: mais simples que Rust (sem borrow checker), mais expressivo e seguro que Go (tipos algébricos, pattern matching, generics completos), mais leve que .NET/JVM (bytecode próprio, sem runtime monolítico), e focada em sistemas grandes desde o design.

## 1.6 Plataformas suportadas

- Windows (x86_64, aarch64)
- Linux (x86_64, aarch64)
- macOS (x86_64, Apple Silicon)

## 1.7 Versão atual

**v0.5.3** — Compilador nativo AOT x86_64 com emissão de binários ELF64 para Linux, Garbage Collector mark-and-sweep, suporte a strings e ponto flutuante (f32/f64) no código nativo, corrotinas async/await e canais CSP, e **FFI C real** (`extern "C"`): a VM resolve símbolos com `dlopen`/`dlsym` e o compilador nativo gera binários dinâmicos com `.dynsym`, `.rela.dyn` (`R_X86_64_GLOB_DAT`), `.got` e `.plt` linkados a `libc.so.6`. Programas sem FFI continuam gerando binários estáticos e autocontidos, sem libc. JIT e alvos nativos macOS/Windows ainda não estão implementados; as limitações detalhadas estão em `documentacao/05-referencia-tecnica.md` e `fibonacci-compiler/FERRAMENTAS.md`.

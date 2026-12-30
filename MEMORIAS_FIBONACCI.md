# Memórias — Linguagem de Programação Fibonacci

Este arquivo armazena todo o conhecimento da pasta `documentacao/` do repositório
`https://github.com/ruuulz121/fibonacci`, lido em 30/12/2026. Serve como
referência para trabalhar com a linguagem Fibonacci (`.fib`).

> **Repositório:** ruuulz121/fibonacci — Linguagem de programação fibonacci e seu
> compilador `fib` (versão 0.6.0), escritos em Rust usando apenas a biblioteca
> padrão (std).

---

## 1. O que é a fibonacci

- Linguagem de programação **estaticamente tipada**, compilada para bytecode,
  multiparadigma, projetada para **aplicações e sistemas de grande porte**.
- Foco: legibilidade, segurança, desempenho previsível, manutenção de longo
  prazo e boa experiência com ferramentas.
- Nome escolhido por ser curto, memorável, fácil de digitar e evocar crescimento
  estruturado.
- **Versão atual:** 0.6.0 (pré-lançamento, API instável).

### Filosofia de design
| Princípio | Descrição |
|-----------|-----------|
| Leitura antes de escrita | Código é lido muito mais vezes do que escrito. |
| Um jeito óbvio de fazer cada coisa | Evitar múltiplas sintaxes para o mesmo propósito. |
| Falhas explícitas e locais | Erros são valores, não saltos ocultos no fluxo de controle. |
| Dependências explícidas | Tudo o que um arquivo precisa é declarado via `import`. |
| Segurança por padrão | Código seguro é o padrão; fronteiras com C são explícitas (`extern "C"`). |
| Ferramentas são parte da linguagem | Compilador vem com formatador, testador e gerenciador de pacotes integrados. |

### Não-objetivos
- Não substituir C/C++ em kernels/sistemas embarcados de hard real-time na v1.0 (GC introduz pausas).
- Não ter herança de implementação de classes (favorece composição: structs + traits).
- Não ter tipagem dinâmica ou gradual (tipagem é estática).
- Não ter exceções implícitas ou não verificadas (todo erro refletido no tipo: `Result`, `Option`).
- Não ser primariamente uma linguagem de script de embutição.

### Comparação rápida
| Característica | fibonacci | Go | Rust | Swift/Kotlin | C# |
|---|---|---|---|---|---|
| Tipagem | Estática + inferência local | Estática + inferência limitada | Estática + inferência | Estática + inferência | Estática + inferência |
| Memória | GC (tracing) | GC | Ownership | ARC / GC | GC |
| Execução | Bytecode VM | Binário nativo | Binário nativo | JVM / LLVM / Native | CLR |
| Concorrência | Corrotinas + canais | Goroutines + canais | Threads async/await | Corrotinas / Structured | async/await |
| Erros | `Result` + `?` (explícito) | `error` valor (explícito) | `Result` + `?` | Exceções / `Result` | Exceções |
| Herança de classe | Não | Não | Não | Sim | Sim |
| FFI C | Sim (`extern "C"`) | Sim (cgo) | Sim | Sim | Sim (P/Invoke) |

### Plataformas suportadas
Windows (x86_64, aarch64), Linux (x86_64, aarch64), macOS (x86_64, Apple Silicon).

---

## 2. Instalação

O distribuível é um único binário `fib` (compilador, VM, formatador, gerenciador de pacotes).

- `fib --version` → `fib 0.1.0` (exemplo)
- Fontes em Rust → compilar com `cargo build --release` em `fibonacci-compiler/`
- Alvos nativos: `x86_64-linux` (ELF64), `x86_64-macos` (Mach-O), `x86_64-windows` (PE32+)

---

## 3. Primeiros passos

```fibonacci
package ola;

fn main(): Unit {
    print("Olá, mundo!\n");
}
```

Execução: `fib run ola.fib`

Regras básicas:
- `package nome;` obrigatório na primeira linha de todo arquivo `.fib`.
- `fn main(): Unit` é o ponto de entrada (sem parâmetros, retorna `Unit`).
- `print` / `println` são built-ins do módulo `io`.
- `import` traz símbolos de outro módulo; `pub` torna visível fora do módulo.
- Variáveis são imutáveis por padrão (`let`); `let mut` para reatribuição.

---

## 4. Guia da linguagem (resumo)

### Variáveis e tipos
- `let nome: tipo = valor;` (imutável), `let mut contador: i32 = 0;`
- Inferência funciona para variáveis locais; parâmetros e globais exigem tipo explícito.
- **Tipos primitivos:** `i8/i16/i32/i64`, `u8/u16/u32/u64`, `f32/f64`, `bool`, `char`, `string` (UTF-8 imutável), `Unit`, `Null`.
- **Não há coerção implícita.** Conversão explícita: `i64(x)`, `string_para_inteiro(s)` (retorna `null` se falhar), `inteiro_para_string(v)`.

### Operadores
- Aritméticos: `+ - * / %` e unário `-`.
- Relacionais: `== != < > <= >=`.
- Lógicos (short-circuit): `&& || !`.
- Atribuição composta: `+= -= *= /= %=`.

### Controle de fluxo
- `if / else if / else` (também expressão: `let s = if x { "a" } else { "b" };`).
- `while`, `loop` (infinito com `break`).
- `match` com padrões literal inteiro, curinga `_`, identificador e construtores de enum:
  ```fibonacci
  let nome = match dia {
      1 => "segunda",
      _ => "invalido",
  };
  ```

### Funções
```fibonacci
[pub] [async] fn nome(param: tipo): tipo_retorno {
    return valor;
}
```
- Tipo de retorno opcional; se omitido, infere `Unit`.
- `async fn` declara corrotina; chamada retorna `Future<T>` sem executar imediatamente.
- Arrays: `let numeros = [10, 20, 30];` (índice a partir de 0).

### Tipos definidos pelo usuário
```fibonacci
struct Ponto { x: i32, y: i32 }
enum Resultado { Sucesso(i32), Falha(string) }
type Identificador = i32
```

### Genéricos
```fibonacci
struct Caixa<T> { conteudo: T }
fn embrulhar<T>(valor: T): Caixa<T> { ... }
```
- Invariantes por padrão. Suportados em `struct`, `enum`, `fn` e `trait`.

### Módulos
- Cada arquivo `.fib` = um módulo. `package` nomeia o pacote.
- `import modulo;`, `from modulo import { f, T };`, `import modulo as apelido;`
- Sem `pub` = privado ao módulo; com `pub` = visível fora.

### Tratamento de erros
- `Result<T, E> { Ok(T), Err(E) }`, `Option<T> { Some(T), None }`.
- `?` propaga erro automaticamente.
- `try { ... } handle Err(e) => { ... } else { ... }` trata localmente.
- `panic!` aborta a corrotina atual (erro de programação).

### Concorrência
- Corrotinas (`async`/`await`) + canais (`Chan<T>`), modelo CSP.
- Executor com work-stealing multi-thread.
- `send(canal, msg);` / `let recebido = recv(canal);`

---

## 5. Referência técnica (gramática EBNF)

Pontos-chave:
- `arquivo_fonte = declaracao_pacote { import } { declaracao_nivel_superior };`
- Tipos: primitivos, ponteiros (`*const T`, `*mut T`), arrays fixos `[T; N]`, `Vec<T>`, tuplas, `Chan<T>`, `Result<T,E>`, `Option<T>`, `Future<T>`, `dyn Trait`.
- Palavras reservadas: `async await break const continue dyn else enum extern false fn for handle if impl import in let loop match mut null package pub recv return send struct try type trait true while`
- Construtores especiais: `Some`, `None`, `Ok`, `Err`, `Self`.
- Semântica: avaliação estrita (esquerda para direita), short-circuit em `&&`/`||`/`if`, blocos são expressões, escopo léxico, GC mark-and-sweep geracional, sem desalocação manual em código seguro.

### FFI C (`extern "C"`, v0.5.3)
```fibonacci
extern "C" {
    fn puts(mensagem: *const u8): i32;
    fn strlen(texto: *const u8): i64;
    fn printf(formato: *const u8, ...): i32;
}
```
- Sem `unsafe`, sem desreferência de ponteiro, sem aritmética de ponteiros.
- Na VM (`fib run`): símbolos resolvidos com `dlopen`/`dlsym`.
- No nativo (`fib build-native`): ELF64 dinâmico ligado a `libc.so.6`.
- Limitações: máx. 6 argumentos por chamada; não misturar inteiros/ponteiros com flutuantes na mesma chamada; sem structs/enums C por valor.

---

## 6. Biblioteca padrão (módulos)

| Módulo | Funções principais |
|--------|-------------------|
| `io` | `print`, `println`, `ler_linha()`, `string_para_inteiro()`, `inteiro_para_string()`, `array_tamanho()`, `array_empurrar()` |
| `json` | `json::stringificar(valor)`, `json::analisar(texto): Result` |
| `net` | `net::get(url): Result<string>` |
| `fs` | `fs::ler_arquivo(caminho): Result`, `fs::escrever_arquivo(caminho, conteudo): Result` |
| `time` | `time::agora(): i64` (ms), `time::dormir(ms): Unit` |
| `test` | `test::assert_igual(atual, esperado)`, `test::assert_vazio(valor)` |
| `collections` | `collections::lista_tamanho(Vec<T>)`, `collections::lista_empurrar(Vec<T>, item)` |
| `string` | `string::tamanho(texto)`, `string::concatenar(a, b)` |

> A biblioteca padrão está na versão 0.1.0; algumas assinaturas podem mudar até a 1.0.

---

## 7. Ferramentas (CLI `fib`)

| Comando | Descrição |
|---------|-----------|
| `fib run <arquivo.fib>` | Executa fonte diretamente na VM. |
| `fib build <arquivo.fib> [-o <saida>]` | Compila para bytecode `.fibc`. |
| `fib build-native <arquivo.fib> [-o <saida>] [--target <alvo>]` | Compila nativo (ELF64/Mach-O/PE32+). |
| `fib test [caminho]` | Executa testes do pacote/arquivo. |
| `fib fmt [arquivos...] [--check]` | Formata código (4 espaços, chaves na mesma linha, etc.). |
| `fib new <nome> [diretorio]` | Cria projeto (`lume.toml`, `src/main.fib`, `testes/`). |
| `fib add <pacote> [versao]` | Adiciona dependência ao `lume.toml`. |
| `fib install [manifesto]` | Instala dependências no registry local (`~/.fibonacci/`). |

Manifesto `lume.toml`:
```toml
[package]
nome = "minha_app"
versao = "0.1.0"

[dependencias]
io = "1.0"
json = "*"
```

---

## 8. Guias práticos (resumo)

- **Conversor de temperatura:** módulo separado + `main` com `io::ler_linha()`.
- **Serviço web:** `net::get` (módulo `net` estabilizado na v1.0).
- **Projeto grande (vários módulos):** `sistema_pagamentos` com `modelo.fib`, `validacao.fib`, `processamento.fib`, `persistencia.fib`, `api.fib` e `testes/`.
- Estrutura recomendada: `lume.toml`, `src/main.fib`, módulos em `src/`, testes em `testes/`.

---

## 9. Catálogo de erros (resumo)

Erros de compilação: `Esperado 'package'`, `Variável não declarada`, `Tipo incompatível`, `Condição de 'if' deve ser booleana`, `match não exaustivo/tipos diferentes`, `? em tipo não-Result/Option`, `Estrutura não declarada`, `Número incorreto de argumentos`, `Operadores lógicos exigem booleanos`.

Erros de runtime (VM): `Divisão por zero`, `Índice fora dos limites`, `Variável local não encontrada`, `Pilha vazia`, `Opcode inválido: 0xXX`.

Erros do gerenciador de pacotes: `lume.toml não encontrado`, `Pacote não encontrado no registry`.

---

## 10. Boas práticas e estilo

### Nomenclatura
| Elemento | Convenção | Exemplo |
|----------|-----------|---------|
| Pacotes | snake_case | `sistema_pagamentos` |
| Módulos/arquivos | snake_case | `processamento.fib` |
| Funções | snake_case | `calcular_total` |
| Variáveis | snake_case | `numero_cliente` |
| Constantes | MAIUSCULO_COM_UNDERLINE | `LIMITE_MAXIMO` |
| Structs | PascalCase | `Transacao` |
| Enums | PascalCase | `StatusTransacao` |
| Variantes enum | PascalCase | `Pendente` |
| Traits | PascalCase | `Serializavel` |
| Genéricos | `T`, `U`, `V` ou descritivos | `T`, `Item` |

### Outras regras
- Um arquivo `.fib` = um módulo; máximo ~300 linhas por arquivo.
- Preferir não usar `pub` a menos que necessário; APIs públicas devem ter comentário de propósito.
- Não ignore erros com `?` sem avaliar propagação; use `try`/`handle` em pontos de entrada (`main`).
- Evite `panic!` em bibliotecas; retorne `Result`.
- Mensagens de erro em português, descritivas.
- Use `async fn` para E/S; prefira canais a estado compartilhado com locks; não use loops `while` ocupados.
- Comentários: `//` linha, `/* ... */` bloco.

### Checklist PR
- Nomes seguem convenções.
- Nenhum `Result` ignorado.
- FFI restrito e com tipos C verificados.
- Funções públicas documentadas.
- Arquivos < 300 linhas (ou justificado).
- Testes cobrem caminhos críticos.
- `fib fmt --check` passou.

---

## 11. Versionamento e changelog (resumo)

SemVer simplificado (`MAJOR.MINOR.PATCH`). Versão atual: **0.6.0**.

- **v0.1.0 / v0.2.0:** Compilador inicial em Rust, VM pilha, std mínimo (`io`, `json`, `net`, `fs`, `time`, `test`, `collections`, `string`), CLI `fib`, formatador, gerenciador de pacotes, documentação completa.
- **v0.4.0:** Compilador AOT nativo x86_64 (ELF64), GC mark-and-sweep geracional, binários estáticos sem libc, `fib build-native`.
- **v0.5.0:** Strings e ponto flutuante (f32/f64) no código nativo.
- **v0.5.3:** FFI C real (`extern "C"`), `ler_linha()`, laços `while`/`loop`.
- **v0.5.4:** Compilação nativa multi-plataforma (Linux ELF64, macOS Mach-O, Windows PE32+).
- **v0.6.0 (atual):** Arrays `[...]`, Structs, `match` completo, conversões `string_para_inteiro()`/`inteiro_para_string()`.
- **v1.0.0 (planejado):** API estável, JIT básico, std estabilizado, registry remoto.

---

## 12. Exemplos de código-chave

### Fatorial recursivo
```fibonacci
package exemplo;

pub fn fatorial(n: i32): i32 {
    if n <= 1 {
        return 1;
    }
    return n * fatorial(n - 1);
}
```

### Fibonacci iterativo
```fibonacci
fn fib(n: i64): i64 {
    if n <= 0 { return 0; }
    if n == 1 { return 1; }
    let mut anterior: i64 = 0;
    let mut atual: i64 = 1;
    let mut i: i64 = 2;
    let um: i64 = 1;
    while i <= n {
        let proximo: i64 = anterior + atual;
        anterior = atual;
        atual = proximo;
        i = i + um;
    }
    return atual;
}
```

### Tratamento de erro com Result
```fibonacci
fn dividir(a: i32, b: i32): Result<i32, string> {
    if b == 0 {
        return Result::Err("divisao por zero");
    }
    return Result::Ok(a / b);
}
```

### Concorrência com canais
```fibonacci
let canal = Chan<string>::new();
async { send(canal, "mensagem"); }
let recebido = recv(canal);
```

---

**Fonte:** https://github.com/ruuulz121/fibonacci (pasta `documentacao/`, lida em 30/12/2026).

# 7. Ferramentas

A fibonacci vem com ferramentas integradas para executar, compilar, testar, formatar e gerenciar dependências.

## 7.1 CLI `fib`

Sintaxe geral:

```
fib <comando> [argumentos] [flags]
```

### Comandos

| Comando | Descrição |
|---------|-----------|
| `fib run <arquivo.fib>` | Executa um programa-fonte diretamente. |
| `fib build <arquivo.fib> [-o <saida>]` | Compila para bytecode `.fibc`. |
| `fib build-native <arquivo.fib> [-o <saida>]` | Compila para ELF64 x86_64 Linux (estático sem FFI; dinâmico com `libc.so.6` se houver `extern "C"`). |
| `fib test [caminho]` | Executa testes do pacote ou de um arquivo. |
| `fib fmt [arquivos...] [--check]` | Formata código-fonte. `--check` apenas verifica. |
| `fib new <nome> [diretorio]` | Cria um novo projeto (`lume.toml`, `src/main.fib`, `testes/`). |
| `fib add <pacote> [versao]` | Adiciona dependência ao `lume.toml`. |
| `fib install [manifesto]` | Instala dependências declaradas. |

### Exemplos

```bash
fib run src/main.fib
fib build src/main.fib -o programa.fibc
fib build-native src/main.fib -o programa
fib test
fib fmt --check src/
fib new minha_app ./projetos
fib add io 1.0
fib install
```

## 7.2 Formatador `fib fmt`

Regras aplicadas:

- Indentação: 4 espaços (sem tabs).
- Chaves de abertura na mesma linha da declaração.
- Espaços ao redor de operadores binários: `a + b`.
- Espaço após palavras-chave: `if`, `else`, `while`, `fn`.
- Uma declaração por linha.

```bash
# Formatar um arquivo
fib fmt arquivo.fib

# Formatar todos os arquivos .fib do projeto
fib fmt .

# Verificar formatação (CI)
fib fmt --check .
# Retorna 0 se tudo formatado, 1 caso contrário.
```

## 7.3 Gerenciador de pacotes

Todo pacote possui um manifesto `lume.toml`:

```toml
[package]
nome = "minha_app"
versao = "0.1.0"

[dependencias]
io = "1.0"
json = "*"
```

### Comandos

```bash
fib add io 1.0        # adiciona ao [dependencias]
fib install           # instala dependências no registry local (~/.fibonacci/packages/)
```

### Fluxo de projeto multi-módulo

1. `fib new calculadora ./projetos` cria a estrutura.
2. Crie módulos em `src/` (ex: `src/calculadora.fib`, `src/validacao.fib`).
3. Em `src/main.fib`, use `import calculadora;` e `import validacao;`.
4. Execute com `fib run src/main.fib` ou rode os testes com `fib test`.

## 7.4 Testes

Os testes são executados com `fib test`. Se houver um diretório `testes/` com arquivos `.fib`, todos são executados.

Exemplo de teste:

```fibonacci
package meu_projeto.teste;

import test;

fn test_soma(): Unit {
    test::assert_igual(2 + 2, 4);
}

fn main(): Unit {
    test_soma();
    print("Testes passaram.\n");
}
```

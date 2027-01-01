# 6. Biblioteca padrão

> **⚠️ Status de implementação (v0.8.0)** — Leia antes de usar este documento:
>
> **O que existe de verdade** (built-ins globais, testados em `cargo test --release`):
> `print`, `println`, `ler_linha`, `string_para_inteiro`, `inteiro_para_string`,
> `array_tamanho`, `array_empurrar`, `canal_novo`, `send`, `recv`, `dormir`, e
> corrotinas `async fn`/`await`. **Built-ins com namespace**: `time::agora()`
> (v0.18.0, VM e nativo) e `fs::ler_arquivo`/`fs::escrever_arquivo`/
> `fs::existe` (v0.19.0, **somente VM** — nativo dá erro claro). Exemplos
> executáveis em `fibonacci-compiler/exemplos/`.
>
> **O que este documento descreve como projeto** (sintaxe com `import` e
> `módulo::função` — `io::`, `json::`, `net::`, `fs::`, `time::`, `test::`,
> `collections::`, `string::`): em sua maioria **não está implementado**.
> Já implementados: `time::agora` (v0.18.0, VM e nativo) e o módulo `fs` —
> `ler_arquivo`/`escrever_arquivo`/`existe` (v0.19.0, **VM**; nativo dá erro
> claro). As demais seções são a especificação planejada; use os built-ins
> globais acima até a implementação. O status verificado de cada recurso
> está em [`13-status-funcionalidades.md`](13-status-funcionalidades.md).

A biblioteca padrão de fibonacci é enxuta e cobre tarefas comuns de aplicações de grande porte. Os módulos são importados com `import nomedomodulo;` ou `from nomedomodulo import { funcao };`.

## 6.1 Módulo `io`

Entrada e saída básica.

### `print(texto: string): Unit`
Imprime texto no terminal sem quebra de linha automática.

```fibonacci
import io;

fn main(): Unit {
    io::print("Olá");
    io::print(" mundo\n");
}
```

### `println(texto: string): Unit`
Imprime texto seguido de quebra de linha.

```fibonacci
io::println("Mensagem completa");
```

### `ler_linha(): string`
Lê uma linha da entrada padrão.

```fibonacci
let nome = io::ler_linha();
io::print("Você digitou: ");
io::print(nome);
io::print("\n");
```

### `time::agora(): i64`
Milissegundos desde o epoch Unix (relógio de parede). Primeiro built-in com
namespace — resolvido pela tabela genérica de built-ins (`"time.agora"`), sem
import de módulo. VM: `SystemTime`; nativo: `gettimeofday` (syscall 96 no
Linux; libSystem via PLT no macOS).

```fibonacci
let t0 = time::agora();
dormir(1000);
print("decorrido(ms)=" + (time::agora() - t0) + "\n");  // ~1000
```

### `dormir(milissegundos: i32): Unit`
Pausa a execução pelo tempo indicado (em milissegundos). No modelo cooperativo
de corrotinas, a pausa suspende o programa inteiro (todas as corrotinas), não
apenas a atual — assim em `fib run` (VM) e no código nativo (`nanosleep`).

```fibonacci
print("antes\n");
dormir(1000);   // pausa ~1 segundo
print("depois\n");
```

### `string_para_inteiro(texto: string): i64`
Converte uma string para inteiro. Retorna `null` se a conversão falhar.

```fibonacci
let n = string_para_inteiro("42");  // 42
let m = string_para_inteiro("abc");  // null
```

### `inteiro_para_string(valor: i64): string`
Converte um inteiro para string.

```fibonacci
let s = inteiro_para_string(100);  // "100"
```

### `array_tamanho(arr: []): i64`
Retorna o número de elementos de um array.

```fibonacci
let arr = [1, 2, 3];
print(array_tamanho(arr));  // 3
```

### `array_empurrar(arr: [], item: any): []`
Adiciona um item ao final do array e retorna o array modificado.

```fibonacci
let arr = [1, 2];
let arr2 = array_empurrar(arr, 3);  // [1, 2, 3]
```

## 6.2 Módulo `json`

Codificação e decodificação JSON.

### `json::stringificar(valor: any): string`
Converte um valor fibonacci para string JSON.

```fibonacci
import json;

let objeto = { nome: "Ana", idade: 30 };
let texto = json::stringificar(objeto);
io::print(texto);
io::print("\n");
```

### `json::analisar(texto: string): Result<any, string>`
Analisa uma string JSON. Retorna `Ok(valor)` ou `Erro(mensagem)`.

```fibonacci
try {
    let dados = json::analisar('{"nome": "Ana"}')?;
    io::print(dados.nome);
} handle Err(e) => {
    io::print("JSON inválido: ");
    io::print(e);
    io::print("\n");
}
```

## 6.3 Módulo `net`

Operações de rede (cliente HTTP simples).

### `net::get(url: string): Result<string, string>`
Faz uma requisição GET e retorna o corpo como string.

```fibonacci
import net;

try {
    let resposta = net::get("https://exemplo.com/api")?;
    io::print(resposta);
} handle Err(e) => {
    io::print("Erro de rede: ");
    io::print(e);
}
```

## 6.4 Módulo `fs`

Sistema de arquivos.

> **⚠️ Status (v0.19.0, Fase 2)**: `fs::ler_arquivo`, `fs::escrever_arquivo`
> e `fs::existe` estão **implementados na VM** (`fib run`, via `std::fs`).
> O backend nativo ainda não os suporta — `fib build-native` dá erro de
> compilação claro apontando para a VM. Não precisam de `import fs;`
> (built-ins com namespace, resolvidos pelo registro genérico de
> built-ins). A spec antiga abaixo (retornar `Result` e usar `?`) foi
> **substituída**: o modelo de erro real da linguagem é erro de execução
> capturável com `try/handle`.

### `fs::ler_arquivo(caminho: string): string`
Lê o conteúdo de um arquivo como string UTF-8. Falha (arquivo inexistente,
UTF-8 inválido, permissão) vira **erro de execução** — capturável com
`try/handle`.

```fibonacci
try {
    let conteudo = fs::ler_arquivo("config.txt");
    print(conteudo);
} handle e => {
    print("Não foi possível ler o arquivo: ");
    print(e);
    print("\n");
}
```

### `fs::escrever_arquivo(caminho: string, conteudo: string): Unit`
Cria/sobrescreve o arquivo com o conteúdo. Falha (permissão, diretório
inexistente) vira erro de execução capturável.

### `fs::existe(caminho: string): bool`
`true` se o caminho existe. Nunca falha — qualquer erro vira `false`.

## 6.5 Módulo `time`

Data e hora.

### `time::agora(): i64`
Retorna o timestamp atual em milissegundos (Unix epoch).

```fibonacci
import time;

let inicio = time::agora();
// ... operação ...
let fim = time::agora();
io::print("Duração: ");
io::print(fim - inicio);
io::print(" ms\n");
```

### `time::dormir(milisegundos: i32): Unit`
Suspende a corrotina atual pelo tempo informado (uso comum em `async`).

```fibonacci
await time::dormir(1000);
```

## 6.6 Módulo `test`

Testes unitários.

### `test::assert_igual(atual: any, esperado: any): Unit`
Verifica se dois valores são iguais. Em caso de falha, aborta o teste com mensagem.

```fibonacci
import test;

fn test_soma(): Unit {
    let resultado = 2 + 2;
    test::assert_igual(resultado, 4);
}
```

### `test::assert_vazio(valor: any): Unit`
Verifica se um valor é `null` ou `Unit`.

### Arrays `[...]`

Arrays são coleções ordenadas de elementos do mesmo tipo.

```fibonacci
let numeros = [1, 2, 3, 4, 5];
print(numeros[0]);  // 1
print(numeros[2]);  // 3
```

Arrays são imutáveis em tamanho. Para adicionar elementos, use `array_empurrar()`.

## 6.7 Módulo `collections`

Estruturas de dados adicionais.

### `collections::lista_tamanho(lista: Vec<T>): i32`
Retorna o tamanho de um vetor.

### `collections::lista_empurrar(lista: Vec<T>, item: T): Unit`
Adiciona item ao final do vetor.

## 6.8 Módulo `string`

Operações com strings.

### `string::tamanho(texto: string): i32`
Retorna o número de caracteres.

### `string::concatenar(a: string, b: string): string`
Une duas strings.

---

> **Nota sobre estabilidade:** A biblioteca padrão está na versão 0.1.0. Algumas assinaturas podem mudar até a versão 1.0. Módulos marcados como "placeholder" na implementação atual terão corpo completo nas próximas versões.

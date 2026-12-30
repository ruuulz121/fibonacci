# 6. Biblioteca padrão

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

## 6.2 Módulo `raylib` (GUI / gráficos 2D)

Bindings para a biblioteca **raylib** (https://www.raylib.com/), uma biblioteca C simples para gráficos 2D, janelas, input e áudio.

> **Requisito:** Para usar no compilador nativo (`build-native`), a biblioteca `libraylib` deve estar instalada no sistema alvo e linkada corretamente. Atualmente o FFI nativo linka automaticamente símbolos declarados com `extern "C"`; para raylib, o linker do sistema alvo deve resolver os símbolos.

### Inicialização

```fibonacci
import raylib;

fn main(): Unit {
    raylib::InitWindow(800, 450, "Minha janela");
    raylib::SetTargetFPS(60);

    while !raylib::WindowShouldClose() {
        raylib::BeginDrawing();
        raylib::ClearBackground(raylib::RAYWHITE);
        raylib::DrawText("Ola, raylib!", 190, 200, 20, raylib::BLACK);
        raylib::EndDrawing();
    }

    raylib::CloseWindow();
}
```

#### `InitWindow(largura: i32, altura: i32, titulo: *const u8): void`
Inicializa a janela e o contexto OpenGL.

#### `CloseWindow(): void`
Fecha a janela e libera recursos.

#### `WindowShouldClose(): bool`
Retorna `true` se a janela deve ser fechada (tecla ESC ou botão fechar).

#### `SetTargetFPS(fps: i32): void`
Define o limite de quadros por segundo.

### Desenho

#### `BeginDrawing(): void`
Inicia o modo de desenho.

#### `EndDrawing(): void`
Finaliza o desenho e exibe o frame na tela.

#### `ClearBackground(cor: i32): void`
Limpa a tela com a cor especificada (formato `0xRRGGBBAA`).

#### `DrawText(texto: *const u8, x: i32, y: i32, tamanho: i32, cor: i32): void`
Desenha texto na tela.

#### `DrawRectangle(x: i32, y: i32, largura: i32, altura: i32, cor: i32): void`
Desenha um retângulo preenchido.

#### `DrawCircle(x: i32, y: i32, raio: f64, cor: i32): void`
Desenha um círculo preenchido.

#### `DrawLine(x1: i32, y1: i32, x2: i32, y2: i32, cor: i32): void`
Desenha uma linha entre dois pontos.

### Cores pré-definidas

As cores são valores inteiros no formato `0xRRGGBBAA`:

| Nome | Valor | Descrição |
|------|-------|-----------|
| `RAYWHITE` | `0xF5F5F5FF` | Branco raylib |
| `BLACK` | `0x000000FF` | Preto |
| `RED` | `0xFF0000FF` | Vermelho |
| `GREEN` | `0x00FF00FF` | Verde |
| `BLUE` | `0x0000FFFF` | Azul |
| `YELLOW` | `0xFFD900FF` | Amarelo |

Exemplo de uso:

```fibonacci
raylib::DrawText("Texto", 10, 10, 20, raylib::RED);
```

### Input

#### `IsKeyPressed(tecla: i32): bool`
Retorna `true` se a tecla foi pressionada no frame atual.

Códigos de tecla comuns:
- `256` = ESC
- `257` = ENTER
- `258` = TAB
- `259` = BACKSPACE
- `260` = INSERT
- `261` = DELETE
- `262` = RIGHT
- `263` = LEFT
- `264` = DOWN
- `265` = UP
- `266` = PAGE_UP
- `267` = PAGE_DOWN
- `268` = HOME
- `269` = END
- `32` = ESPAÇO
- `48` a `57` = 0 a 9
- `65` a `90` = A a Z

## 6.3 Módulo `json`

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

## 6.4 Módulo `net`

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

## 6.5 Módulo `fs`

Sistema de arquivos.

### `fs::ler_arquivo(caminho: string): Result<string, string>`
Lê o conteúdo de um arquivo.

```fibonacci
import fs;

try {
    let conteudo = fs::ler_arquivo("config.txt")?;
    io::print(conteudo);
} handle Err(e) => {
    io::print("Não foi possível ler o arquivo: ");
    io::print(e);
}
```

### `fs::escrever_arquivo(caminho: string, conteudo: string): Result<Unit, string>`
Escreve conteúdo em um arquivo.

## 6.6 Módulo `time`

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

## 6.7 Módulo `test`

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

## 6.8 Módulo `collections`

Estruturas de dados adicionais.

### `collections::lista_tamanho(lista: Vec<T>): i32`
Retorna o tamanho de um vetor.

### `collections::lista_empurrar(lista: Vec<T>, item: T): Unit`
Adiciona item ao final do vetor.

## 6.9 Módulo `string`

Operações com strings.

### `string::tamanho(texto: string): i32`
Retorna o número de caracteres.

### `string::concatenar(a: string, b: string): string`
Une duas strings.

---

> **Nota sobre estabilidade:** A biblioteca padrão está na versão 0.1.0. Algumas assinaturas podem mudar até a versão 1.0. Módulos marcados como "placeholder" na implementação atual terão corpo completo nas próximas versões.

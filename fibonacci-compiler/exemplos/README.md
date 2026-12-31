# Exemplos de FFI C (v0.5.3)

- `ffi_c.fib` — exemplo funcional na VM (`fib run`) e compilável no nativo
  (`fib build-native`). Usa `puts`, `strlen`, `abs`, `printf` (variádica só
  com inteiros) e `fflush`.
- `ffi_float_nativo.fib` — exemplo de `printf` com `f64` **apenas para o
  compilador nativo**. A VM v0.5.3 rejeita chamadas variádicas que misturam
  argumentos inteiros/ponteiros e flutuantes; veja as limitações em
  `../FERRAMENTAS.md` e `../../documentacao/05-referencia-tecnica.md`.

## Executar na VM

```bash
git clone https://github.com/ruuulz121/fibonacci.git
cd fibonacci/fibonacci-compiler
cargo build --release
./target/release/fib run exemplos/ffi_c.fib
```

Saída esperada:

```
Ola do C via FFI!
17
42
printf: 20 + 22 = 42
```

## Compilar para Linux x86_64

```bash
./target/release/fib build-native exemplos/ffi_c.fib -o /tmp/ffi_c
./target/release/fib build-native exemplos/ffi_float_nativo.fib -o /tmp/ffi_float
```

Sem `extern "C"`, `build-native` gera ELF64 estático e autocontido. Com
`extern "C"`, gera ELF64 dinâmico com `DT_NEEDED libc.so.6`. Os binários
gerados são para Linux x86_64 e devem ser executados em Linux (neste ambiente
macOS eles são validados com `file`, `objdump` e validador ELF em Python).

## Corrotinas e canais (v0.8.0)

- `async_basico.fib` — corrotinas `async fn`/`await`: chamadas criam Futuros,
  `await` suspende até concluir. Verificado: `dobra(21) = 42`, `soma(42, 8) = 50`.
- `produtor_consumidor.fib` — produtor assíncrono envia 1..5 por canal síncrono;
  `main` consome com `recv` (suspende até haver envio) e finaliza com `await`.
  Verificado: valores `1 2 3 4 5` e `produtor concluído`.

Executar:

```bash
./target/release/fib run exemplos/async_basico.fib
./target/release/fib run exemplos/produtor_consumidor.fib
```

Cobertos por testes em `tests/concorrencia_integracao.rs`.

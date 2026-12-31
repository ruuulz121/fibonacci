# 5. Referência técnica

Esta seção é a especificação formal da linguagem fibonacci.

## 5.1 Gramática completa em EBNF

Convenções: `=` definição, `;` término, `\|` alternativa, `[ ... ]` opcional, `{ ... }` repetição, `( ... )` agrupamento, `"..."` terminal literal.

```ebnf
arquivo_fonte = declaracao_pacote { declaracao_importacao } { declaracao_nivel_superior } ;

declaracao_pacote = "package" identificador ";" ;

declaracao_importacao = "import" caminho_modulo [ "as" identificador ] ";"
                       | "from" caminho_modulo "import" "{" lista_importacao "} ";" ;

caminho_modulo = identificador { "." identificador } ;

lista_importacao = identificador [ "as" identificador ] { "," identificador [ "as" identificador ] } ;

declaracao_nivel_superior
    = declaracao_variavel_global
    | declaracao_constante
    | declaracao_funcao
    | declaracao_externa
    | declaracao_estrutura
    | enumeracao
    | declaracao_tipo_apelido
    | declaracao_trait
    | bloco_impl
    ;

declaracao_variavel_global = [ "pub" ] "let" [ "mut" ] identificador ":" tipo "=" expressao ";" ;

declaracao_constante = [ "pub" ] "const" identificador ":" tipo "=" expressao ";" ;

declaracao_funcao = [ "pub" ] [ "async" ] "fn" identificador
                   [ "<" parametro_tipo { "," parametro_tipo } ">" ]
                   "(" [ lista_parametros ] ")"
                   [ ":" tipo ]
                   bloco ;

declaracao_externa = "extern" "\"C\"" "{" { assinatura_externa } "}" ";" ;

assinatura_externa = "fn" identificador "(" [ parametros_externos ] ")" [ ":" tipo ] ";" ;

parametros_externos = parametro_externo { "," parametro_externo } [ "," "..." ] ;

parametro_externo = identificador ":" tipo ;

lista_parametros = parametro { "," parametro } ;

parametro = identificador ":" tipo ;

parametro_tipo = identificador ":" tipo ;

declaracao_estrutura = [ "pub" ] "struct" identificador
                      [ "<" parametro_tipo { "," parametro_tipo } ">" ]
                      "{" declaracao_campo { "," declaracao_campo } "}" ";" ;

declaracao_campo = identificador ":" tipo ;

enumeracao = [ "pub" ] "enum" identificador
            [ "<" parametro_tipo { "," parametro_tipo } ">" ]
            "{" variacao_enum { "," variacao_enum } "}" ";" ;

variacao_enum = identificador [ "(" tipo { "," tipo } ")" ] ;

declaracao_tipo_apelido = "type" identificador "=" tipo ";" ;

declaracao_trait = [ "pub" ] "trait" identificador
                  [ "<" parametro_tipo { "," parametro_tipo } ">" ]
                  [ ":" limite_trait { "," limite_trait } ]
                  "{" assinatura_metodo { ";" assinatura_metodo } "}" ";" ;

limite_trait = identificador ;

assinatura_metodo = identificador "(" [ lista_parametros ] ")" [ ":" tipo ] ;

bloco_impl = "impl" [ "<" parametro_tipo { "," parametro_tipo } ">" ]
            identificador [ "for" tipo ]
            "{" { declaracao_funcao } "}" ";" ;

tipo
    = tipo_primitivo
    | tipo_ponteiro
    | tipo_estruturado
    | tipo_funcao
    | tipo_canal
    | tipo_resultado
    | tipo_opcao
    | tipo_futuro
    | tipo_dinamico
    | identificador [ "<" tipo { "," tipo } ">" ]
    ;

tipo_primitivo = "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64"
               | "f32" | "f64" | "bool" | "char" | "string" | "Null" | "Unit" ;

tipo_ponteiro = "*" [ "const" | "mut" ] tipo ;

tipo_estruturado = "[" tipo ";" expressao "]"
                 | "Vec" "<" tipo ">"
                 | "(" tipo { "," tipo } ")" ;

tipo_funcao = "fn" "(" [ tipo { "," tipo } ] ")" ":" tipo ;

tipo_canal = "Chan" "<" tipo ">" ;

tipo_resultado = "Result" "<" tipo "," tipo ">" ;

tipo_opcao = "Option" "<" tipo ">" ;

tipo_futuro = "Future" "<" tipo ">" ;

tipo_dinamico = "dyn" identificador ;

expressao = expressao_atribuicao ;

expressao_atribuicao
    = expressao_condicional
    | identificador operador_atribuicao expressao_atribuicao
    ;

operador_atribuicao = "=" | "+=" | "-=" | "*=" | "/=" | "%=" ;

expressao_condicional
    = "if" expressao bloco [ "else" ( expressao_condicional | bloco ) ]
    | expressao_match
    | expressao_logico_ou
    ;

expressao_match
    = "match" expressao "{" { padrao "=>" expressao ";" } "_" "=>" expressao ";" "}" ;

expressao_logico_ou = expressao_logico_e { "||" expressao_logico_e } ;

expressao_logico_e = expressao_igualdade { "&&" expressao_igualdade } ;

expressao_igualdade = expressao_relacional { ( "==" | "!=" ) expressao_relacional } ;

expressao_relacional = expressao_aditiva { ( "<" | ">" | "<=" | ">=" ) expressao_aditiva } ;

expressao_aditiva = expressao_multiplicativa { ( "+" | "-" ) expressao_multiplicativa } ;

expressao_multiplicativa = expressao_unario { ( "*" | "/" | "%" ) expressao_unario } ;

expressao_unario
    = ( "!" | "-" | "+" | "*" | "&" | "await" | "send" | "recv" ) expressao_unario
    | expressao_postfixo
    ;

expressao_postfixo = expressao_atomica { sufixo } ;

sufixo
    = "(" [ argumentos ] ")"
    | "[" expressao "]"
    | "." identificador
    | "?"
    ;

argumentos = expressao { "," expressao } ;

expressao_atomica
    = literal
    | identificador
    | "(" expressao ")"
    | bloco
    | expressao_match
    | expressao_try
    | constructo_estrutura
    | constructo_array
    | constructo_enum
    ;

literal = numeral_inteiro | numeral_ponto_flutuante | caractere | cadeia
        | "true" | "false" | "null" ;

bloco = "{" { declaracao_local | expressao } "}" ;

declaracao_local = declaracao_variavel_local | expressao ";" ;

declaracao_variavel_local = "let" [ "mut" ] identificador [ ":" tipo ] "=" expressao ";" ;

expressao_match = "match" expressao "{" { branch_match } "}" ;

branch_match = padrao "=>" expressao "," ;

padrao
    = literal
    | identificador
    | "_"
    | "(" padrao { "," padrao } ")"
    | identificador "(" [ padrao { "," padrao } "]" ")" ;

expressao_try = "try" bloco { "handle" padrao "=>" bloco } [ "else" bloco ] ;

constructo_estrutura = identificador "{" { inicializacao_campo { "," inicializacao_campo } } "}" ;

inicializacao_campo = identificador ":" expressao ;

constructo_array = "[" expressao { "," expressao } "]" | "[" expressao ";" expressao "]" ;

constructo_enum = identificador "::" identificador "(" [ expressao { "," expressao } "]" ) ;
```

## 5.2 Palavras reservadas

As seguintes palavras não podem ser usadas como identificadores:

```
async, await, break, const, continue, dyn, else, enum, extern, false, fn, for,
handle, if, impl, import, in, let, loop, match, mut, null, package, pub, recv,
return, send, struct, try, type, trait, true, while
```

Observação: `unsafe` não é palavra reservada nem existe na linguagem. Em
`extern "C"`, o parser aceita `:` (sintaxe canônica) e também `->` antes do
tipo de retorno, por compatibilidade com código antigo; omitir o retorno
equivale a `Unit`. Em `parametros_externos`, `...` exige ao menos um
parâmetro fixo antes. `const` e `mut` depois de `*` são aceitos como
modificadores de ponteiro em tipos FFI.

Construtores especiais (não reservados, mas com significado fixo): `Some`, `None`, `Ok`, `Err`, `Self`.

## 5.3 Regras de tipos

### Tipagem estática com inferência local

- Variáveis locais (`let`) inferem o tipo da expressão à direita.
- Parâmetros de funções nomeadas exigem anotação explícita.
- O tipo de retorno de `fn` é opcional; se omitido, infere `Unit`.

### Não há coerção implícita

```fibonacci
let a: i32 = 10;
let b: i64 = i64(a);   // correto: conversão explícita
let c: i64 = a;        // ERRO: i32 não se converte implicitamente em i64
```

### Tipos compostos

| Tipo | Sintaxe | Exemplo |
|------|---------|---------|
| Array fixo | `[T; N]` | `[i32; 5]` |
| Vetor dinâmico | `Vec<T>` | `Vec<string>` |
| Tupla | `(T1, T2)` | `(i32, string)` |
| Canal | `Chan<T>` | `Chan<string>` |
| Resultado | `Result<T, E>` | `Result<i32, string>` |
| Opção | `Option<T>` | `Option<i32>` |
| Futuro | `Future<T>` | `Future<string>` |
| Dinâmico | `dyn Trait` | `dyn Desenhavel` |

### Genéricos

São invariantes por padrão. Suportados em `struct`, `enum`, `fn` e `trait`.

### Traits

Declaram contratos de métodos. `impl Trait for Tipo` provê a implementação. Dispatch dinâmico usa `dyn NomeDoTrait`.

## 5.4 Semântica de execução

### Avaliação

- **Estrita (eager)**: argumentos avaliados da esquerda para a direita antes da chamada.
- **Short-circuit**: `&&`, `\|\|`, `if` não avaliam ramos desnecessários.
- Blocos `{}` são expressões; o valor é a última expressão ou `Unit`.

### Escopo

Léxico (estático). Blocos criam novo escopo. Variáveis capturadas por closures são por referência imutável, a menos que `move` seja usado.

### Memória

Os valores são geridos por posse e `Rc` do Rust na VM: strings em
`Rc<String>`, arrays/structs por valor (`Vec<Valor>`/`HashMap`) — o último dono
libera cada valor e ciclos de referência são impossíveis, portanto não há
vazamento de valores sem GC. Os **registros** da VM (canais e futuros) passam
por limpeza mark-and-sweep própria (`VM::limpar_registros`, gatilho a cada 512
entradas): marca a partir das raízes (pilha, locais, globais, buffers) e remove
entradas inalcançáveis. O heap experimental de `gc.rs` (mark-and-sweep
generacional) **não está acoplado** à VM; o antigo `runtime.rs` (código morto)
foi removido na v0.8.1. Não há desalocação manual em código de usuário.

### Concorrência (status real v0.8.0)

- `async fn` declara corrotina; a chamada (`ChamarAsync`) cria o frame da
  corrotina, enfileira no escalonador e retorna um `Valor::Futuro` sem executar
  o corpo imediatamente.
- `await` (opcode `Suspender`) suspende o frame atual; quando a corrotina
  conclui, o futuro é marcado e o awaiter retoma com o valor.
- O executor é **cooperativo e single-thread** (fila de frames prontos + filas
  de bloqueio por canal). Não há work-stealing nem threads do SO.
- Canais: `canal_novo()` cria canal síncrono; `send` com receptor bloqueado faz
  rendezvous direto; `recv` em canal vazio suspende a corrotina. O valor de um
  emissor bloqueado por buffer cheio é preservado até a entrega.
- Corrotinas pendentes sem `await` são executadas antes do encerramento
  (fire-and-forget).
- Limitações: sem sleep/dormir; interleaving apenas em pontos de bloqueio;
  `async`/`await` não são gerados em código nativo.
- Testes: `tests/concorrencia_integracao.rs`; exemplos em `exemplos/`.

### Erros (status real v0.8.0)

- Erros em runtime (índice fora dos limites, divisão por zero, tipos inválidos)
  encerram o programa **ou** são capturados por `try/handle` no mesmo frame.
- `try { } handle e => { }` registra o handler no opcode `Tentar` (IP + marca da
  pilha); em erro, a VM desfaz a pilha até a marca, salta para o handler e
  empilha a mensagem (vinculada a `e` quando o padrão é identificador).
- `?` sobre valor `Null` levanta erro capturável; sobre valor não-nulo, passa.
- `try { } else { }` sem handlers usa o `else` como fallback de erro.
- O tipo `Result<T, E>` existe na gramática mas **não tem implementação em
  runtime** nesta versão; o mesmo vale para `Option<T>` e `panic!`.
- `try/handle` não é gerado em código nativo (erro claro do compilador).

### FFI (v0.5.3)

A declaração de funções C usa o bloco `extern "C"`:

```fibonacci
extern "C" {
    fn puts(mensagem: *const u8): i32;
    fn strlen(texto: *const u8): i64;
    fn abs(x: i32): i32;
    fn printf(formato: *const u8, ...): i32;
}
```

As funções declaradas são chamadas como funções comuns, sem `unsafe`:

```fibonacci
let n = strlen("abc");
printf("resultado: %d\n", abs(-42));
```

Semântica implementada na v0.5.3:

- **Explicitidade:** apenas declarações `extern "C"` acessam C; não há bloco
  `unsafe`, desreferência de ponteiro, `&` sobre variável nem aritmética de
  ponteiros. Ponteiros servem para passar strings C (`*const u8`/`*mut u8`),
  `null` e valores opacos devolvidos por C.
- **Tipos suportados:** inteiros com ou sem sinal (`i8`..`i64`, `u8`..`u64`),
  `f32`, `f64`, `bool`, `char`, `string`/`*const u8`/`*mut u8` e ponteiros
  `*T`. Na checagem de tipos, inteiros são compatíveis entre si para facilitar
  literais e declarações C; `string` é compatível com ponteiro para byte e
  `null` com qualquer ponteiro. A conversão de retorno respeita a largura e o
  sinal declarados.
- **Na VM (`fib run`):** cada símbolo é resolvido em tempo de execução com
  `dlopen`/`dlsym` na biblioteca C do sistema (libc no Linux, libSystem no
  macOS) e chamado pela ABI da plataforma. Strings da linguagem viram buffers
  C terminados em NUL durante a chamada; retornos `*u8`/`*const u8`/`string`
  são lidos como texto C terminado em NUL.
- **No compilador nativo (`fib build-native`):** programas com `extern "C"`
  geram ELF64 dinâmico para Linux x86_64 com `PT_INTERP`
  `/lib64/ld-linux-x86-64.so.2`, `.hash`, `.dynsym`/`.dynstr`, `.rela.dyn`
  (`R_X86_64_GLOB_DAT`), `.got`, `.plt`, `.dynamic` e `DT_NEEDED libc.so.6`.
  Cada função externa vira um stub PLT de 16 bytes (`jmp *slot(%rip)`). O
  `%al` é preenchido com o número de registradores XMM em chamadas
  variádicas, e `f32` é convertido de/para `f64` na fronteira (a convenção
  interna usa SSE2 escalar em `f64`). Programas sem `extern "C"` continuam
  estáticos, com syscalls Linux diretas e sem libc.

#### Limitações da FFI na v0.5.3

- **VM:** no máximo 6 argumentos por chamada; todos os argumentos devem ser
  inteiros/ponteiros ou todos flutuantes (não misture `printf("%d %f", ...)`
  na mesma chamada); funções variádicas aceitam apenas argumentos
  inteiros/ponteiros e retorno inteiro; `f32` é passado como `f64` (`double`)
  pela ABI da VM — declare funções C de ponto flutuante com `f64`/`double`.
- **Nativo:** apenas `extern "C"` e apenas símbolos de `libc.so.6` (não há
  linkagem de bibliotecas arbitrárias, como `libm.so.6`, nem opções `-l`/`-L`);
  no máximo 6 argumentos inteiros/ponteiro e 8 flutuantes em registradores
  (argumentos na pilha não são suportados); o binário é vinculado em
  `0x400000` (não PIE) e não recebe `argc`/`argv`.
- **Geral:** sem suporte a `struct`/`union`/`enum` C por valor, callbacks,
  ponteiros para funções C ou alocação/desreferência de memória; o retorno de
  `*u8`/`*const u8` é interpretado como string C. Na VM, a conversão de
  retorno `*T` não-byte devolve o endereço como inteiro; no nativo, apenas o
  tipo `Ponteiro` opaco é transportado.
- **Validação:** neste ambiente macOS x86_64 não é possível executar
  diretamente um ELF Linux; os binários nativos são validados com `file`,
  `objdump`, `xxd`, validador ELF em Python e harness de código x86_64. A
  execução final de binários nativos (estáticos ou dinâmicos) deve ser feita
  em Linux x86_64.

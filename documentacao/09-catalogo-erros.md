# 9. Catálogo de erros

Este catálogo lista as mensagens mais comuns do compilador e da VM, com causa e solução.

## Erros de compilação (estáticos)

| Mensagem | Causa | Solução |
|----------|-------|---------|
| `Esperado 'package' no início do arquivo` | O arquivo `.fib` não começa com `package nome;` | Adicione `package nomedopacote;` na primeira linha |
| `Esperado identificador, encontrado X` | Falta o nome após uma palavra-chave | Forneça um identificador válido, ex: `let x: i32 = 0;` |
| `Variável 'x' não declarada` | Usar `x` sem `let` | Declare: `let x: tipo = valor;` |
| `Tipo incompatível: esperado i32, recebido string` | Atribuição ou operação com tipos diferentes | Use conversão explícita: `i64(x)`, `string_para_inteiro(s)` |
| `Operadores aritméticos exigem tipos numéricos` | Usar `+` ou `-` em strings ou booleanos | Converta para numérico antes da operação |
| `Condição de 'if' deve ser booleana` | `if 1 { }` ou `if "texto" { }` | Use comparação: `if x == 1 { }` |
| `Todos os ramos de 'match' devem retornar o mesmo tipo` | Ramos do match com tipos diferentes | Unifique os tipos ou use `Unit` |
| `Operador '?' usado em tipo não-Result/Option` | `let x = valor?;` onde `valor` é `i32` | Use `?` apenas em `Result<T, E>` ou `Option<T>` |
| `Estrutura 'Ponto' não declarada` | Usar `Ponto` sem definir `struct` | Defina `struct Ponto { ... }` antes do uso |
| `Campo 'x' não existe em 'Ponto'` | Acessar campo inexistente | Verifique a definição da struct |
| `Número incorreto de argumentos na chamada de função` | Chamar com mais ou menos parâmetros | Ajuste a chamada ou a assinatura da função |
| `Operadores lógicos exigem operandos booleanos` | `1 && 2` | Use `1 == 1 && 2 == 2` |

## Erros de tempo de execução (VM)

| Mensagem | Causa | Solução |
|----------|-------|---------|
| `Divisão por zero` | `a / b` com `b == 0` | Verifique se o divisor não é zero antes de dividir |
| `Índice fora dos limites` | `vetor[i]` com `i` inválido | Verifique o índice antes de acessar |
| `Variável local não encontrada` | Bug do compilador/VM | Recompile o programa; se persistir, reporte como bug |
| `Pilha vazia` | Erro interno da VM | Recompile e execute novamente; reporte se persistir |
| `Opcode inválido: 0xXX` | Arquivo `.fibc` corrompido | Recompile o programa-fonte |

## Erros do gerenciador de pacotes

| Mensagem | Causa | Solução |
|----------|-------|---------|
| `Arquivo lume.toml não encontrado` | Executar `fib install` fora de um projeto | Crie o projeto com `fib new` ou informe o caminho do manifesto |
| `Pacote 'nome' não encontrado no registry` | Dependência não existe ou não foi publicada | Verifique o nome e versão no `lume.toml` |

## Como reportar erros

Se encontrar uma mensagem não listada aqui, abra uma issue no repositório do projeto incluindo:

1. O código-fonte que gera o erro.
2. O comando executado (`fib run`, `fib build`, etc.).
3. A mensagem de erro completa.
4. A versão do `fib` (`fib --version`).

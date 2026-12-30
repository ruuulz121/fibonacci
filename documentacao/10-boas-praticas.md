# 10. Boas práticas e convenções de estilo

Este capítulo reúne convenções recomendadas para projetos grandes em fibonacci, assegurando legibilidade, manutenção e colaboração entre muitos desenvolvedores.

## 10.1 Nomenclatura

| Elemento | Convenção | Exemplo |
|----------|-----------|---------|
| Pacotes | `snake_case` | `sistema_pagamentos` |
| Módulos/arquivos | `snake_case` | `processamento.fib` |
| Funções | `snake_case` | `calcular_total`, `validar_email` |
| Variáveis | `snake_case` | `numero_cliente`, `saldo_disponível` |
| Constantes | `MAIUSCULO_COM_UNDERLINE` | `LIMITE_MAXIMO`, `TAXA_JUROS` |
| Structs | `PascalCase` | `Transacao`, `Cliente`, `ContaBancaria` |
| Enums | `PascalCase` | `StatusTransacao`, `NivelAcesso` |
| Variantes de enum | `PascalCase` | `Pendente`, `Aprovado` |
| Traits | `PascalCase` | `Serializavel`, `Comparavel` |
| Parâmetros genéricos | `T`, `U`, `V` ou descritivos | `T`, `Item`, `Chave` |

## 10.2 Estrutura de arquivos

- Um arquivo `.fib` = um módulo.
- Use `package` com o nome do pacote em todos os arquivos.
- Mantenha arquivos pequenos e com responsabilidade única (máximo ~300 linhas por arquivo).
- Agrupe tipos relacionados em módulos próprios: `modelo.fib`, `validacao.fib`, `persistencia.fib`.

## 10.3 Visibilidade

- Prefira **não usar `pub`** a menos que o símbolo seja realmente necessário fora do módulo.
- Funções auxiliares privadas devem ficar no mesmo arquivo onde são usadas.
- APIs públicas (`pub`) devem ter documentação mínima (comentário acima explicando propósito).

## 10.4 Tratamento de erros

- Não ignore erros com `?` sem avaliar se é adequado propagar.
- Use `try` / `handle` para tratamento local em pontos de entrada (ex: `main`).
- Evite `panic!` em bibliotecas; retorne `Result` e deixe o chamador decidir.
- Mensagens de erro em português, descritivas: `"valor deve ser positivo"` em vez de `"erro"`.

## 10.5 Concorrência

- Use `async fn` para operações de E/S (rede, arquivo, banco de dados).
- Prefira canais (`Chan<T>`) a estado compartilhado com locks.
- Não bloqueie corrotinas com loops `while` ocupados; use `await` e canais.
- Canais sem buffer bloqueiam o remetente até que alguém receba; considere buffers para produtores rápidos.

## 10.6 Comentários e documentação

- Use `//` para comentários de linha.
- Use `/* ... */` para blocos maiores.
- Documente funções públicas com uma linha resumida:

```fibonacci
// Calcula o valor total de uma transação incluindo taxas.
pub fn calcular_total(transacao: Transacao): i64 {
    ...
}
```

## 10.7 Exemplo de arquivo bem estruturado

```fibonacci
package sistema_pagamentos;

// Limite máximo de valor por transação (em centavos).
const LIMITE_MAXIMO: i64 = 1_000_000;

pub struct Transacao {
    pub id: i64,
    pub valor: i64,
    pub status: string,
}

pub fn validar(t: Transacao): Result<Unit, string> {
    if t.valor <= 0 {
        return Result::Err("valor deve ser positivo");
    }
    if t.valor > LIMITE_MAXIMO {
        return Result::Err("valor excede o limite permitido");
    }
    return Result::Ok(Unit);
}
```

## 10.8 Checklist para revisão de código (pull requests)

- [ ] Todos os nomes seguem as convenções de nomenclatura.
- [ ] Nenhum erro de tipo ignorado (todos os `Result` são tratados ou propagados).
- [ ] Chamadas FFI (`extern "C"`) restritas ao necessário e com tipos C correspondentes verificados.
- [ ] Funções públicas têm comentário de propósito.
- [ ] Arquivos têm menos de 300 linhas (ou foram justificados).
- [ ] Testes unitários cobrem os caminhos críticos.
- [ ] `fib fmt --check` passou nos arquivos alterados.

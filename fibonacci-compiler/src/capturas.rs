//! Análise de capturas de closures (compartilhada entre o compilador de
//! bytecode e o backend nativo).
//!
//! Duas passadas puras sobre o AST, antes da emissão:
//! 1. `coletar_declaracoes_local` — nomes declarados (params + `let`s) sem
//!    descer em closures aninhadas (os `let`s delas pertencem a elas);
//! 2. `coletar_livres_*` — nomes livres (identificadores crus não declarados
//!    no nível; identificadores em posição de chamada são funções, resolvidas
//!    em runtime; `alvo` de atribuição é referência — padrão contador
//!    `n = n + 1`). Closures aninhadas contribuem com os próprios nomes
//!    livres (re-exportados para o nível atual — a exclusão por
//!    `declared` NÃO se aplica a essa contribuição: é exatamente o que
//!    alimenta a promoção a célula e o re-exporto).

use std::collections::HashSet;

use crate::ast::{Bloco, Comando, Expressao};

// ---------------------------------------------------------------------------
// Análise de capturas de closures (v0.21.0)
//
// Duas passadas puras sobre o AST, antes da emissão:
// 1. `coletar_declaracoes_local` — nomes declarados (params + `let`s) sem
//    descer em closures aninhadas (os `let`s delas pertencem a elas);
// 2. `coletar_livres_*` — nomes livres (identificadores crus não declarados
//    no nível; identificadores em posição de chamada são funções, resolvidas
//    em runtime; `alvo` de atribuição é referência — padrão contador
//    `n = n + 1`). Closures aninhadas contribuem com os próprios nomes
//    livres (re-exportados para o nível atual).
// ---------------------------------------------------------------------------

pub fn push_livre(free: &mut Vec<String>, declared: &HashSet<String>, nome: &str) {
    if !declared.contains(nome) && !free.iter().any(|f| f == nome) {
        free.push(nome.to_string());
    }
}

/// Nomes declarados em um bloco (`let`s), sem descer em closures aninhadas.
pub fn coletar_declaracoes_local(bloco: &Bloco, declared: &mut HashSet<String>) {
    for cmd in &bloco.comandos {
        match cmd {
            Comando::DeclaracaoLocal { nome, .. } => {
                declared.insert(nome.clone());
            }
            Comando::Expressao(e) => coletar_declaracoes_expr_local(e, declared),
            Comando::While { corpo, .. } => coletar_declaracoes_local(corpo, declared),
            Comando::Loop { corpo, .. } => coletar_declaracoes_local(corpo, declared),
            Comando::Quebra | Comando::Continuar => {}
        }
    }
}

/// Descendentes de blocos DENTRO de expressões (if/try/match/bloco) — sem
/// descer em closures aninhadas (os `let`s delas pertencem a elas).
pub fn coletar_declaracoes_expr_local(expr: &Expressao, declared: &mut HashSet<String>) {
    match expr {
        Expressao::Bloco(b) => coletar_declaracoes_local(b, declared),
        Expressao::If { entao, senao, .. } => {
            coletar_declaracoes_local(entao, declared);
            if let Some(s) = senao {
                coletar_declaracoes_local(s, declared);
            }
        }
        Expressao::Try { bloco, tratamentos, senao } => {
            coletar_declaracoes_local(bloco, declared);
            for (_, h) in tratamentos {
                coletar_declaracoes_local(h, declared);
            }
            if let Some(s) = senao {
                coletar_declaracoes_local(s, declared);
            }
        }
        Expressao::Match { ramos, .. } => {
            for ramo in ramos {
                coletar_declaracoes_expr_local(&ramo.corpo, declared);
            }
        }
        Expressao::Fechamento { .. } => {}
        _ => {}
    }
}

/// Nomes livres de uma expressão (referências a variáveis deste nível).
pub fn coletar_livres_expr(expr: &Expressao, declared: &HashSet<String>, free: &mut Vec<String>) {
    match expr {
        Expressao::Identificador(n) => push_livre(free, declared, n),
        Expressao::Chamada { funcao, argumentos } => {
            // Identificador em posição de chamada: função nomeada (tabela de
            // símbolos) OU variável local guardando closure (v0.27.0:
            // autorreferência em recursão via closure — `let f = fn(x) {
            // ... f(x-1) ... }`). O scanner não conhece escopos: empurra o
            // nome como livre CANDIDATO — a promoção (free ∩ declaradas) e a
            // resolução de captura (variáveis locais) filtram funções
            // nomeadas/built-ins sem efeito colateral.
            match funcao.as_ref() {
                Expressao::Identificador(nome) => push_livre(free, declared, nome),
                outra => coletar_livres_expr(outra, declared, free),
            }
            for a in argumentos {
                coletar_livres_expr(a, declared, free);
            }
        }
        Expressao::Fechamento { parametros, corpo, .. } => {
            // Closure aninhada: os nomes livres dela (menos os declarados
            // nela mesma) são referências deste nível. A exclusão por
            // `declared` NÃO se aplica aqui: uma referência da closure
            // aninhada a um nome declarado neste nível é exatamente o que
            // alimenta a promoção a célula (captura por referência) e o
            // re-exporto para níveis externos.
            let mut d_inner: HashSet<String> =
                parametros.iter().map(|(n, _)| n.clone()).collect();
            coletar_declaracoes_local(corpo, &mut d_inner);
            let mut f_inner: Vec<String> = Vec::new();
            coletar_livres_bloco(corpo, &d_inner, &mut f_inner);
            for n in f_inner {
                if !free.iter().any(|f| *f == n) {
                    free.push(n);
                }
            }
        }
        Expressao::Metodo { objeto, .. } => coletar_livres_expr(objeto, declared, free),
        Expressao::Campo { objeto, .. } => coletar_livres_expr(objeto, declared, free),
        Expressao::Indexacao { objeto, indice } => {
            coletar_livres_expr(objeto, declared, free);
            coletar_livres_expr(indice, declared, free);
        }
        Expressao::Binario { esquerda, direita, .. } => {
            coletar_livres_expr(esquerda, declared, free);
            coletar_livres_expr(direita, declared, free);
        }
        Expressao::Unario { operando, .. } => coletar_livres_expr(operando, declared, free),
        Expressao::PropagarErro(inner)
        | Expressao::Esperar(inner)
        | Expressao::EnviarCanal(inner)
        | Expressao::ReceberCanal(inner) => {
            coletar_livres_expr(inner, declared, free);
        }
        Expressao::Atribuicao { alvo, valor } => {
            // O alvo é referência: `n = n + 1` dentro de closure captura `n`.
            push_livre(free, declared, alvo);
            coletar_livres_expr(valor, declared, free);
        }
        Expressao::AtribuicaoComposta { alvo, valor, .. } => {
            push_livre(free, declared, alvo);
            coletar_livres_expr(valor, declared, free);
        }
        Expressao::If { condicao, entao, senao } => {
            coletar_livres_expr(condicao, declared, free);
            coletar_livres_bloco(entao, declared, free);
            if let Some(s) = senao {
                coletar_livres_bloco(s, declared, free);
            }
        }
        Expressao::Try { bloco, tratamentos, senao } => {
            coletar_livres_bloco(bloco, declared, free);
            for (_, h) in tratamentos {
                coletar_livres_bloco(h, declared, free);
            }
            if let Some(s) = senao {
                coletar_livres_bloco(s, declared, free);
            }
        }
        Expressao::Match { expressao, ramos } => {
            coletar_livres_expr(expressao, declared, free);
            for ramo in ramos {
                coletar_livres_expr(&ramo.corpo, declared, free);
            }
        }
        Expressao::ConstrucaoEstrutura { campos, .. } => {
            for (_, v) in campos {
                coletar_livres_expr(v, declared, free);
            }
        }
        Expressao::ConstrucaoArray { elementos, .. } => {
            for e in elementos {
                coletar_livres_expr(e, declared, free);
            }
        }
        Expressao::ArrayRepetido { elemento, tamanho } => {
            coletar_livres_expr(elemento, declared, free);
            coletar_livres_expr(tamanho, declared, free);
        }
        Expressao::ConstrucaoEnum { argumentos, .. } => {
            for a in argumentos {
                coletar_livres_expr(a, declared, free);
            }
        }
        Expressao::Bloco(b) => coletar_livres_bloco(b, declared, free),
        Expressao::Spawn { argumentos, .. } => {
            // O nome é função (tabela de símbolos); os argumentos são referências.
            for a in argumentos {
                coletar_livres_expr(a, declared, free);
            }
        }
        Expressao::Retorno { valor } => {
            if let Some(v) = valor {
                coletar_livres_expr(v, declared, free);
            }
        }
        Expressao::Literal(_) | Expressao::CaminhoModulo { .. } => {}
    }
}

/// Coleta todos os `return expr` (com valor) de um bloco (v0.28.0) — usada
/// pela inferência de retorno de closures sem anotação (type checker e
/// nativo). Varredura recursiva: blocos, if/else, laços, try e match.
/// Retornos DENTRO de closures aninhadas não contam (pertencem ao lambda
/// interno — cada um infere o seu).
pub fn coletar_returns_valor<'a>(bloco: &'a Bloco, out: &mut Vec<&'a Expressao>) {
    for cmd in &bloco.comandos {
        match cmd {
            Comando::Expressao(Expressao::Retorno { valor: Some(v) }) => out.push(&**v),
            Comando::Expressao(e) => coletar_returns_expr(e, out),
            Comando::DeclaracaoLocal { valor, .. } => coletar_returns_expr(valor, out),
            Comando::While { corpo, .. } | Comando::Loop { corpo, .. } => {
                coletar_returns_valor(corpo, out)
            }
            Comando::Quebra | Comando::Continuar => {}
        }
    }
}

fn coletar_returns_expr<'a>(expr: &'a Expressao, out: &mut Vec<&'a Expressao>) {
    match expr {
        Expressao::Retorno { valor: Some(v) } => out.push(&**v),
        Expressao::Retorno { .. } => {}
        Expressao::If { entao, senao, .. } => {
            coletar_returns_valor(entao, out);
            if let Some(s) = senao {
                coletar_returns_valor(s, out);
            }
        }
        Expressao::Bloco(b) => coletar_returns_valor(b, out),
        Expressao::Try { bloco, tratamentos, senao } => {
            coletar_returns_valor(bloco, out);
            for (_, h) in tratamentos {
                coletar_returns_valor(h, out);
            }
            if let Some(s) = senao {
                coletar_returns_valor(s, out);
            }
        }
        Expressao::Match { ramos, .. } => {
            for ramo in ramos {
                coletar_returns_expr(&ramo.corpo, out);
            }
        }
        // Closures aninhadas: os retornos pertencem ao lambda interno.
        Expressao::Fechamento { .. } => {}
        _ => {}
    }
}

/// Nomes livres de um bloco.
pub fn coletar_livres_bloco(bloco: &Bloco, declared: &HashSet<String>, free: &mut Vec<String>) {
    for cmd in &bloco.comandos {
        match cmd {
            Comando::DeclaracaoLocal { valor, .. } => {
                coletar_livres_expr(valor, declared, free)
            }
            Comando::Expressao(e) => coletar_livres_expr(e, declared, free),
            Comando::While { condicao, corpo } => {
                coletar_livres_expr(condicao, declared, free);
                coletar_livres_bloco(corpo, declared, free);
            }
            Comando::Loop { corpo } => coletar_livres_bloco(corpo, declared, free),
            Comando::Quebra | Comando::Continuar => {}
        }
    }
}

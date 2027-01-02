//! Analisador sintático (parser) da linguagem fibonacci.
//! Implementa um parser descendente recursivo seguindo a EBNF da Etapa 2.

use crate::ast::*;
use crate::lexer::{Token, TokenComSpan};

pub struct Parser {
    tokens: Vec<TokenComSpan>,
    posicao: usize,
}

impl Parser {
    pub fn new(tokens: Vec<TokenComSpan>) -> Self {
        Self { tokens, posicao: 0 }
    }

    /// Analisa todos os tokens e retorna as declarações de nível superior.
    pub fn parse(&mut self) -> Result<Vec<Declaracao>, String> {
        let mut declaracoes = Vec::new();

        // Declaração de pacote (obrigatória no primeiro token)
        if !self.eh(Token::Pacote) {
            return Err("Esperado 'package' no início do arquivo".to_string());
        }
        self.avancar(); // consome 'package'
        let nome_pacote = self.espera_identificador()?;
        self.espera(Token::PontoEVirgula)?;

        // Importações (opcionais)
        while self.eh(Token::Importar) || self.eh(Token::De) {
            declaracoes.push(self.parse_importacao()?);
        }

        // Declarações de nível superior
        while !self.eh(Token::FimDeArquivo) {
            if self.eh(Token::Externo) {
                // Um bloco `extern "C" { ... }` pode declarar várias funções.
                let mut externas = self.parse_externo_c()?;
                declaracoes.append(&mut externas);
            } else {
                declaracoes.push(self.parse_declaracao_nivel_superior()?);
            }
        }

        Ok(declaracoes)
    }

    fn parse_importacao(&mut self) -> Result<Declaracao, String> {
        if self.eh(Token::Importar) {
            self.avancar(); // 'import'
            let modulo = self.ler_caminho_modulo()?;
            let alias = if self.eh(Token::Como) {
                self.avancar(); // 'as'
                Some(self.espera_identificador()?)
            } else {
                None
            };
            self.espera(Token::PontoEVirgula)?;
            Ok(Declaracao::Importacao { modulo, simbolos: vec![], alias })
        } else {
            self.avancar(); // 'from'
            let modulo = self.ler_caminho_modulo()?;
            self.espera(Token::Importar)?; // 'import'
            self.espera(Token::AbreChave)?; // '{'
            let mut simbolos = Vec::new();
            loop {
                let simbolo = self.espera_identificador()?;
                let local = if self.eh(Token::Como) {
                    self.avancar(); // 'as'
                    self.espera_identificador()?
                } else {
                    simbolo.clone()
                };
                simbolos.push((simbolo, local));
                if self.eh(Token::Virgula) {
                    self.avancar();
                    continue;
                }
                break;
            }
            self.espera(Token::FechaChave)?; // '}'
            self.espera(Token::PontoEVirgula)?;
            Ok(Declaracao::Importacao { modulo, simbolos, alias: None })
        }
    }

    fn ler_caminho_modulo(&mut self) -> Result<String, String> {
        if let Token::String(caminho) = &self.token_atual().token {
            let caminho = caminho.clone();
            self.avancar();
            if caminho.trim().is_empty() {
                return Err("Caminho de módulo não pode estar vazio".to_string());
            }
            return Ok(caminho);
        }
        let primeiro = self.espera_identificador()?;
        let mut caminho = primeiro;
        while self.eh(Token::Ponto) {
            self.avancar();
            let proximo = self.espera_identificador()?;
            caminho = format!("{}.{}", caminho, proximo);
        }
        Ok(caminho)
    }

    fn parse_declaracao_nivel_superior(&mut self) -> Result<Declaracao, String> {
        let publico = self.eh(Token::Publico);
        if publico { self.avancar(); }

        if self.eh(Token::Let) {
            return self.parse_variavel_global(publico);
        }
        if self.eh(Token::Const) {
            return self.parse_constante(publico);
        }
        if self.eh(Token::Fn) {
            return self.parse_funcao(publico, false);
        }
        if self.eh(Token::Async) {
            self.avancar(); // consome 'async'
            if !self.eh(Token::Fn) {
                return Err("'async' deve anteceder 'fn'".to_string());
            }
            // parse_funcao consome 'fn' e o nome da função.
            return self.parse_funcao(publico, true);
        }
        if self.eh(Token::Estrutura) {
            return self.parse_estrutura(publico);
        }
        if self.eh(Token::Enum) {
            return self.parse_enum(publico);
        }
        if self.eh(Token::Tipo) {
            return self.parse_tipo_apelido();
        }
        if self.eh(Token::Trait) {
            return self.parse_trait(publico);
        }
        if self.eh(Token::Impl) {
            return self.parse_impl();
        }
        Err(format!(
            "Esperado uma declaração de nível superior, encontrado {:?}",
            self.token_atual()
        ))
    }

    /// Analisa um bloco `extern "C" { fn a(...): T; fn b(...): T; }`.
    /// Retorna uma declaração `FuncaoExterna` para cada função do bloco.
    fn parse_externo_c(&mut self) -> Result<Vec<Declaracao>, String> {
        self.avancar(); // consome 'extern'

        if !matches!(self.token_atual().token, Token::String(_)) {
            return Err("Esperado \"C\" após 'extern'".to_string());
        }
        let biblioteca = self.espera_string_literal()?;
        if biblioteca != "C" {
            return Err(format!(
                "Biblioteca externa '{}' não suportada; use extern \"C\"",
                biblioteca
            ));
        }

        self.espera(Token::AbreChave)?;
        let mut funcoes = Vec::new();
        while !self.eh(Token::FechaChave) && !self.eh(Token::FimDeArquivo) {
            self.espera(Token::Fn)?;
            funcoes.push(self.parse_funcao_externa(&biblioteca)?);
        }
        self.espera(Token::FechaChave)?;

        if funcoes.is_empty() {
            return Err("Bloco extern \"C\" vazio: declare ao menos uma função".to_string());
        }
        Ok(funcoes)
    }

    fn espera_string_literal(&mut self) -> Result<String, String> {
        match self.token_atual().token {
            Token::String(ref s) => {
                let s = s.clone();
                self.avancar();
                Ok(s)
            }
            _ => Err("Esperado uma string literal".to_string()),
        }
    }

    /// Verifica se o token atual inicia `...` (três tokens `Ponto`).
    fn eh_reticencias(&self) -> bool {
        matches!(
            (
                self.tokens.get(self.posicao).map(|t| &t.token),
                self.tokens.get(self.posicao + 1).map(|t| &t.token),
                self.tokens.get(self.posicao + 2).map(|t| &t.token),
            ),
            (Some(Token::Ponto), Some(Token::Ponto), Some(Token::Ponto))
        )
    }

    fn parse_funcao_externa(&mut self, biblioteca: &str) -> Result<Declaracao, String> {
        let nome = self.espera_identificador()?;

        self.espera(Token::AbreParentes)?;
        let mut parametros = Vec::new();
        let mut variadica = false;
        if !self.eh(Token::FechaParentes) {
            loop {
                if self.eh_reticencias() {
                    // consome os três pontos
                    self.avancar();
                    self.avancar();
                    self.avancar();
                    variadica = true;
                    break;
                }
                let nome_param = self.espera_identificador()?;
                self.espera(Token::DoisPontos)?;
                let tipo_param = self.parse_tipo()?;
                parametros.push((nome_param, tipo_param));
                if self.eh(Token::Virgula) {
                    self.avancar();
                } else {
                    break;
                }
            }
        }
        self.espera(Token::FechaParentes)?;

        if variadica && parametros.is_empty() {
            return Err(format!(
                "Função externa '{}': assinatura variádica exige ao menos um parâmetro fixo",
                nome
            ));
        }

        // Aceita tanto `: Tipo` (sintaxe canônica da linguagem) quanto `-> Tipo`
        // (comum em exemplos de FFI que imitam C/Rust).
        let retorno = if self.eh(Token::DoisPontos) {
            self.avancar();
            Some(self.parse_tipo()?)
        } else if self.eh(Token::Menos) {
            self.avancar();
            self.espera(Token::Maior)?;
            Some(self.parse_tipo()?)
        } else {
            None
        };

        self.espera(Token::PontoEVirgula)?;

        Ok(Declaracao::FuncaoExterna {
            nome,
            biblioteca: biblioteca.to_string(),
            parametros,
            retorno,
            variadica,
        })
    }

    fn parse_variavel_global(&mut self, publico: bool) -> Result<Declaracao, String> {
        self.avancar(); // 'let'
        let mutavel = self.eh(Token::Mut);
        if mutavel { self.avancar(); }
        let nome = self.espera_identificador()?;
        self.espera(Token::DoisPontos)?;
        let tipo = self.parse_tipo()?;
        self.espera(Token::Atribuicao)?;
        let valor = self.parse_expressao()?;
        self.espera(Token::PontoEVirgula)?;
        Ok(Declaracao::VariavelGlobal { publico, mutavel, nome, tipo, valor })
    }

    fn parse_constante(&mut self, publico: bool) -> Result<Declaracao, String> {
        self.avancar(); // 'const'
        let nome = self.espera_identificador()?;
        self.espera(Token::DoisPontos)?;
        let tipo = self.parse_tipo()?;
        self.espera(Token::Atribuicao)?;
        let valor = self.parse_expressao()?;
        self.espera(Token::PontoEVirgula)?;
        Ok(Declaracao::Constante { publico, nome, tipo, valor })
    }

    fn parse_funcao(&mut self, publico: bool, assincrono: bool) -> Result<Declaracao, String> {
        self.avancar(); // 'fn'
        let nome = self.espera_identificador()?;

        // Parâmetros genéricos (opcional): fn nome<T, U>(...)
        let mut parametros_tipo = Vec::new();
        if self.eh(Token::Menor) {
            self.avancar();
            while !self.eh(Token::Maior) {
                let nome_gen = self.espera_identificador()?;
                let tipo_gen = Tipo::Generico(nome_gen.clone());
                parametros_tipo.push((nome_gen, tipo_gen));
                if self.eh(Token::Virgula) { self.avancar(); } else { break; }
            }
            self.espera(Token::Maior)?;
        }

        self.espera(Token::AbreParentes)?;
        let mut parametros = Vec::new();
        if !self.eh(Token::FechaParentes) {
            loop {
                let nome_param = self.espera_identificador()?;
                self.espera(Token::DoisPontos)?;
                let tipo_param = self.parse_tipo()?;
                parametros.push((nome_param, tipo_param));
                if self.eh(Token::Virgula) { self.avancar(); } else { break; }
            }
        }
        self.espera(Token::FechaParentes)?;

        let retorno = if self.eh(Token::DoisPontos) {
            self.avancar();
            Some(self.parse_tipo()?)
        } else {
            None
        };

        let corpo = self.parse_bloco()?;
        Ok(Declaracao::Funcao {
            publico,
            assincrono,
            nome,
            parametros_tipo,
            parametros,
            retorno,
            corpo,
        })
    }

    fn parse_estrutura(&mut self, publico: bool) -> Result<Declaracao, String> {
        self.avancar(); // 'struct'
        let nome = self.espera_identificador()?;

        // Parâmetros genéricos opcionais: struct Caixa<T> { ... }
        let mut parametros_tipo = Vec::new();
        if self.eh(Token::Menor) {
            self.avancar();
            while !self.eh(Token::Maior) {
                let nome_gen = self.espera_identificador()?;
                let tipo_gen = Tipo::Generico(nome_gen.clone());
                parametros_tipo.push((nome_gen, tipo_gen));
                if self.eh(Token::Virgula) { self.avancar(); } else { break; }
            }
            self.espera(Token::Maior)?;
        }

        self.espera(Token::AbreChave)?;
        let mut campos = Vec::new();
        while !self.eh(Token::FechaChave) {
            let nome_campo = self.espera_identificador()?;
            self.espera(Token::DoisPontos)?;
            let tipo_campo = self.parse_tipo()?;
            campos.push((nome_campo, tipo_campo));
            if self.eh(Token::Virgula) { self.avancar(); } else { break; }
        }
        self.espera(Token::FechaChave)?;
        self.espera(Token::PontoEVirgula)?;
        Ok(Declaracao::Estrutura { publico, nome, campos, parametros_tipo })
    }

    // Adicionar suporte para return no parse_bloco
    fn parse_comando_retorno(&mut self) -> Result<Comando, String> {
        self.avancar(); // 'return'
        let valor = if self.eh(Token::PontoEVirgula) || self.eh(Token::FechaChave) {
            None
        } else {
            Some(self.parse_expressao()?)
        };
        self.espera(Token::PontoEVirgula)?;
        Ok(Comando::Expressao(Expressao::Retorno { valor: valor.map(Box::new) }))
    }

    fn parse_enum(&mut self, publico: bool) -> Result<Declaracao, String> {
        self.avancar(); // 'enum'
        let nome = self.espera_identificador()?;

        // Parâmetros genéricos opcionais: enum Resultado<T, E> { ... }
        let mut parametros_tipo = Vec::new();
        if self.eh(Token::Menor) {
            self.avancar();
            while !self.eh(Token::Maior) {
                let nome_gen = self.espera_identificador()?;
                let tipo_gen = Tipo::Generico(nome_gen.clone());
                parametros_tipo.push((nome_gen, tipo_gen));
                if self.eh(Token::Virgula) { self.avancar(); } else { break; }
            }
            self.espera(Token::Maior)?;
        }

        self.espera(Token::AbreChave)?;
        let mut variacoes = Vec::new();
        while !self.eh(Token::FechaChave) {
            let nome_var = self.espera_identificador()?;
            let mut tipos = Vec::new();
            if self.eh(Token::AbreParentes) {
                self.avancar();
                while !self.eh(Token::FechaParentes) {
                    tipos.push(self.parse_tipo()?);
                    if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                }
                self.espera(Token::FechaParentes)?;
            }
            variacoes.push(VariacaoEnum { nome: nome_var, tipos });
            if self.eh(Token::Virgula) { self.avancar(); } else { break; }
        }
        self.espera(Token::FechaChave)?;
        self.espera(Token::PontoEVirgula)?;
        Ok(Declaracao::Enumeracao { publico, nome, parametros_tipo, variacoes })
    }

    fn parse_tipo_apelido(&mut self) -> Result<Declaracao, String> {
        self.avancar(); // 'type'
        let nome = self.espera_identificador()?;
        self.espera(Token::Atribuicao)?;
        let tipo = self.parse_tipo()?;
        self.espera(Token::PontoEVirgula)?;
        Ok(Declaracao::TipoAlias { nome, tipo })
    }

    fn parse_trait(&mut self, publico: bool) -> Result<Declaracao, String> {
        self.avancar(); // 'trait'
        let nome = self.espera_identificador()?;
        self.espera(Token::AbreChave)?;
        let mut metodos = Vec::new();
        while !self.eh(Token::FechaChave) {
            self.espera(Token::Fn)?;
            let nome_metodo = self.espera_identificador()?;
            self.espera(Token::AbreParentes)?;
            let mut parametros = Vec::new();
            if !self.eh(Token::FechaParentes) {
                loop {
                    let nome_p = self.espera_identificador()?;
                    if nome_p == "self" && !self.eh(Token::DoisPontos) {
                        // `self` sem anotação em assinatura de trait.
                        parametros.push((nome_p, Tipo::Generico("Self".to_string())));
                    } else {
                        self.espera(Token::DoisPontos)?;
                        let tipo_p = self.parse_tipo()?;
                        parametros.push((nome_p, tipo_p));
                    }
                    if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                }
            }
            self.espera(Token::FechaParentes)?;
            let retorno = if self.eh(Token::DoisPontos) {
                self.avancar();
                Some(self.parse_tipo()?)
            } else {
                None
            };
            self.espera(Token::PontoEVirgula)?;
            metodos.push(AssinaturaMetodo { nome: nome_metodo, parametros, retorno });
        }
        self.espera(Token::FechaChave)?;
        // `;` final é opcional (aceita `trait X { ... }` e `trait X { ... };`).
        if self.eh(Token::PontoEVirgula) {
            self.avancar();
        }
        Ok(Declaracao::Trait { publico, nome, metodos })
    }

    fn parse_impl(&mut self) -> Result<Declaracao, String> {
        self.avancar(); // 'impl'
        let primeiro = self.espera_identificador()?;
        // Duas formas:
        //   `impl Trait for Tipo { ... }` — implementação de trait
        //   `impl Tipo { ... }`          — implementação inerente
        let (tipo_alvo, para_tipo) = if self.eh(Token::Para) {
            self.avancar(); // 'for'
            let alvo = self.espera_identificador()?;
            (alvo, Some(primeiro))
        } else {
            (primeiro, None)
        };
        self.espera(Token::AbreChave)?;
        let mut metodos = Vec::new();
        while !self.eh(Token::FechaChave) {
            metodos.push(self.parse_decl_funcao()?);
        }
        self.espera(Token::FechaChave)?;
        // `;` final é opcional (aceita `impl X { ... }` e `impl X { ... };`).
        if self.eh(Token::PontoEVirgula) {
            self.avancar();
        }
        Ok(Declaracao::Impl { tipo_alvo, para_tipo, metodos })
    }

    fn parse_decl_funcao(&mut self) -> Result<DeclFuncao, String> {
        let assincrono = if self.eh(Token::Async) {
            self.avancar();
            true
        } else {
            false
        };
        self.espera(Token::Fn)?;
        let nome = self.espera_identificador()?;
        self.espera(Token::AbreParentes)?;
        let mut parametros = Vec::new();
        if !self.eh(Token::FechaParentes) {
            loop {
                let nome_p = self.espera_identificador()?;
                if nome_p == "self" && !self.eh(Token::DoisPontos) {
                    // Parâmetro `self` sem anotação (estilo Rust), usado em
                    // métodos de `impl`/`trait`.
                    parametros.push((nome_p, Tipo::Generico("Self".to_string())));
                } else {
                    self.espera(Token::DoisPontos)?;
                    let tipo_p = self.parse_tipo()?;
                    parametros.push((nome_p, tipo_p));
                }
                if self.eh(Token::Virgula) { self.avancar(); } else { break; }
            }
        }
        self.espera(Token::FechaParentes)?;
        let retorno = if self.eh(Token::DoisPontos) {
            self.avancar();
            Some(self.parse_tipo()?)
        } else {
            None
        };
        let corpo = self.parse_bloco()?;
        Ok(DeclFuncao { assincrono, nome, parametros, retorno, corpo })
    }

    /// Corpo de um lambda após o `fn` já consumido (v0.21.0; `assincrono`
    /// marca a closure async — v0.29.0).
    fn parse_lambda_corpo(&mut self, assincrono: bool) -> Result<Expressao, String> {
        self.espera(Token::AbreParentes)?;
        let mut parametros = Vec::new();
        if !self.eh(Token::FechaParentes) {
            loop {
                let nome_param = self.espera_identificador()?;
                self.espera(Token::DoisPontos)?;
                let tipo_param = self.parse_tipo()?;
                parametros.push((nome_param, tipo_param));
                if self.eh(Token::Virgula) { self.avancar(); } else { break; }
            }
        }
        self.espera(Token::FechaParentes)?;
        let retorno = if self.eh(Token::DoisPontos) {
            self.avancar();
            Some(Box::new(self.parse_tipo()?))
        } else {
            None
        };
        let corpo = self.parse_bloco()?;
        Ok(Expressao::Fechamento { parametros, retorno, corpo, assincrono })
    }

    // --------- Expressões ---------

    fn parse_expressao(&mut self) -> Result<Expressao, String> {
        self.parse_atribuicao()
    }

    fn parse_atribuicao(&mut self) -> Result<Expressao, String> {
        let expr = self.parse_condicional()?;
        if let Expressao::Identificador(nome) = expr {
            if self.eh(Token::Atribuicao) {
                self.avancar();
                let valor = self.parse_atribuicao()?;
                return Ok(Expressao::Atribuicao { alvo: nome, valor: Box::new(valor) });
            }
            if self.eh(Token::MaisAtribuicao) || self.eh(Token::MenosAtribuicao) ||
               self.eh(Token::VezesAtribuicao) || self.eh(Token::DivisaoAtribuicao) ||
               self.eh(Token::ModuloAtribuicao) {
                let op = match self.token_atual().token {
                    Token::MaisAtribuicao => OperadorBinario::Mais,
                    Token::MenosAtribuicao => OperadorBinario::Menos,
                    Token::VezesAtribuicao => OperadorBinario::Vezes,
                    Token::DivisaoAtribuicao => OperadorBinario::Divisao,
                    Token::ModuloAtribuicao => OperadorBinario::Modulo,
                    _ => unreachable!(),
                };
                self.avancar();
                let valor = self.parse_atribuicao()?;
                return Ok(Expressao::AtribuicaoComposta { operador: op, alvo: nome, valor: Box::new(valor) });
            }
            return Ok(Expressao::Identificador(nome));
        }
        Ok(expr)
    }

    fn parse_condicional(&mut self) -> Result<Expressao, String> {
        if self.eh(Token::Se) {
            self.avancar(); // 'if'
            let condicao = self.parse_expressao()?;
            // parse_bloco já consome as chaves de abertura e fechamento.
            let entao = self.parse_bloco()?;
            let senao = if self.eh(Token::Senao) {
                self.avancar();
                if self.eh(Token::Se) {
                    // else if: reaproveita o nó If como bloco de um único comando.
                    let encadeado = self.parse_condicional()?;
                    Some(Expressao::Bloco(Bloco {
                        comandos: vec![Comando::Expressao(encadeado)],
                    }))
                } else {
                    Some(Expressao::Bloco(self.parse_bloco()?))
                }
            } else {
                None
            };
            return Ok(Expressao::If { condicao: Box::new(condicao), entao, senao: senao.map(|b| match b { Expressao::Bloco(bl) => bl, _ => unreachable!() }) });
        }
        self.parse_logico_ou()
    }

    fn parse_logico_ou(&mut self) -> Result<Expressao, String> {
        let mut esquerda = self.parse_logico_e()?;
        while self.eh(Token::Ou) {
            self.avancar();
            let direita = self.parse_logico_e()?;
            esquerda = Expressao::Binario { esquerda: Box::new(esquerda), operador: OperadorBinario::Ou, direita: Box::new(direita) };
        }
        Ok(esquerda)
    }

    fn parse_logico_e(&mut self) -> Result<Expressao, String> {
        let mut esquerda = self.parse_igualdade()?;
        while self.eh(Token::E) {
            self.avancar();
            let direita = self.parse_igualdade()?;
            esquerda = Expressao::Binario { esquerda: Box::new(esquerda), operador: OperadorBinario::E, direita: Box::new(direita) };
        }
        Ok(esquerda)
    }

    fn parse_igualdade(&mut self) -> Result<Expressao, String> {
        let mut esquerda = self.parse_relacional()?;
        while self.eh(Token::Igual) || self.eh(Token::Diferente) {
            let operador = match self.token_atual().token {
                Token::Igual => OperadorBinario::Igual,
                Token::Diferente => OperadorBinario::Diferente,
                _ => unreachable!(),
            };
            self.avancar();
            let direita = self.parse_relacional()?;
            esquerda = Expressao::Binario { esquerda: Box::new(esquerda), operador, direita: Box::new(direita) };
        }
        Ok(esquerda)
    }

    fn parse_relacional(&mut self) -> Result<Expressao, String> {
        let mut esquerda = self.parse_aditiva()?;
        while self.eh(Token::Menor) || self.eh(Token::Maior) || self.eh(Token::MenorIgual) || self.eh(Token::MaiorIgual) {
            let operador = match self.token_atual().token {
                Token::Menor => OperadorBinario::Menor,
                Token::Maior => OperadorBinario::Maior,
                Token::MenorIgual => OperadorBinario::MenorIgual,
                Token::MaiorIgual => OperadorBinario::MaiorIgual,
                _ => unreachable!(),
            };
            self.avancar();
            let direita = self.parse_aditiva()?;
            esquerda = Expressao::Binario { esquerda: Box::new(esquerda), operador, direita: Box::new(direita) };
        }
        Ok(esquerda)
    }

    fn parse_aditiva(&mut self) -> Result<Expressao, String> {
        let mut esquerda = self.parse_multiplicativa()?;
        while self.eh(Token::Mais) || self.eh(Token::Menos) {
            let operador = match self.token_atual().token {
                Token::Mais => OperadorBinario::Mais,
                Token::Menos => OperadorBinario::Menos,
                _ => unreachable!(),
            };
            self.avancar();
            let direita = self.parse_multiplicativa()?;
            esquerda = Expressao::Binario { esquerda: Box::new(esquerda), operador, direita: Box::new(direita) };
        }
        Ok(esquerda)
    }

    fn parse_multiplicativa(&mut self) -> Result<Expressao, String> {
        let mut esquerda = self.parse_unario()?;
        while self.eh(Token::Vezes) || self.eh(Token::Divisao) || self.eh(Token::Modulo) {
            let operador = match self.token_atual().token {
                Token::Vezes => OperadorBinario::Vezes,
                Token::Divisao => OperadorBinario::Divisao,
                Token::Modulo => OperadorBinario::Modulo,
                _ => unreachable!(),
            };
            self.avancar();
            let direita = self.parse_unario()?;
            esquerda = Expressao::Binario { esquerda: Box::new(esquerda), operador, direita: Box::new(direita) };
        }
        Ok(esquerda)
    }

    fn parse_unario(&mut self) -> Result<Expressao, String> {
        if self.eh(Token::Nao) || self.eh(Token::Menos) || self.eh(Token::Mais) ||
           self.eh(Token::Esperar) || self.eh(Token::EnviarOp) || self.eh(Token::ReceberOp) {
            let operador = match self.token_atual().token {
                Token::Nao => OperadorUnario::Nao,
                Token::Menos => OperadorUnario::Menos,
                Token::Mais => OperadorUnario::Mais,
                Token::Esperar => OperadorUnario::Esperar,
                Token::EnviarOp => OperadorUnario::Enviar,
                Token::ReceberOp => OperadorUnario::Receber,
                _ => unreachable!(),
            };
            self.avancar();
            let operando = self.parse_unario()?;
            return Ok(Expressao::Unario { operador, operando: Box::new(operando) });
        }
        self.parse_postfixo()
    }

    fn parse_postfixo(&mut self) -> Result<Expressao, String> {
        let mut expressao = self.parse_atomica()?;
        loop {
            if self.eh(Token::AbreParentes) {
                self.avancar();
                let mut argumentos = Vec::new();
                if !self.eh(Token::FechaParentes) {
                    loop {
                        argumentos.push(self.parse_expressao()?);
                        if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                    }
                }
                self.espera(Token::FechaParentes)?;
                expressao = Expressao::Chamada { funcao: Box::new(expressao), argumentos };
            } else if self.eh(Token::Ponto) {
                self.avancar();
                let nome = self.espera_identificador()?;
                if self.eh(Token::AbreParentes) {
                    // Chamada de método: objeto.metodo(args)
                    self.avancar();
                    let mut argumentos = Vec::new();
                    if !self.eh(Token::FechaParentes) {
                        loop {
                            argumentos.push(self.parse_expressao()?);
                            if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                        }
                    }
                    self.espera(Token::FechaParentes)?;
                    expressao = Expressao::Metodo { objeto: Box::new(expressao), metodo: nome, argumentos };
                } else {
                    // Acesso a campo: objeto.campo
                    expressao = Expressao::Campo { objeto: Box::new(expressao), campo: nome };
                }
            } else if self.eh(Token::AbreColchete) {
                self.avancar();
                let indice = self.parse_expressao()?;
                self.espera(Token::FechaColchete)?;
                expressao = Expressao::Indexacao { objeto: Box::new(expressao), indice: Box::new(indice) };
            } else if self.eh(Token::PontoInterrogacao) {
                // '?' propagação de erro: o valor da expressão à esquerda
                // é verificado; se for Nulo, vira um erro capturável por try/handle.
                self.avancar();
                expressao = Expressao::PropagarErro(Box::new(expressao));
            } else {
                break;
            }
        }
        Ok(expressao)
    }

    fn parse_atomica(&mut self) -> Result<Expressao, String> {
        match self.token_atual().token {
            Token::NumeroInteiro(_) | Token::NumeroFlutuante(_) | Token::Caractere(_) |
            Token::String(_) | Token::Verdadeiro | Token::Falso | Token::Nulo => {
                let literal = self.parse_literal()?;
                Ok(Expressao::Literal(literal))
            }
            Token::Spawn => {
                // spawn nome(args) — paralelismo real (v0.23.0): roda a
                // função nomeada em um isolate (thread + VM própria) e
                // devolve o identificador para join(h).
                self.avancar(); // 'spawn'
                let nome = self.espera_identificador()?;
                self.espera(Token::AbreParentes)?;
                let mut argumentos = Vec::new();
                if !self.eh(Token::FechaParentes) {
                    loop {
                        argumentos.push(self.parse_expressao()?);
                        if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                    }
                }
                self.espera(Token::FechaParentes)?;
                Ok(Expressao::Spawn { nome, argumentos })
            }
            Token::Fn => {
                // Lambda (fechamento): `fn(params): tipo { corpo }` como
                // expressão (v0.21.0) — função anônima que captura as
                // variáveis locais da função envolvente por referência.
                // Em nível de declaração, `fn` continua sendo função
                // nomeada (dispatch anterior ao parse de expressões).
                self.avancar(); // 'fn'
                self.parse_lambda_corpo(false)
            }
            // v0.29.0: closure async — `async fn(params): tipo { corpo }`
            // como expressão: a chamada cria corrotina + futuro (o `await`
            // desempacota o valor), como numa `async fn` nomeada.
            Token::Async => {
                self.avancar(); // 'async'
                self.espera(Token::Fn)?;
                self.parse_lambda_corpo(true)
            }
            Token::Identificador(_) => {
                let nome = self.espera_identificador()?;
                if self.eh(Token::DuploDoisPontos) {
                    // modulo::simbolo — resolvido pelo carregador de módulos
                    // (pode ser namespace de módulo ou variação de enum).
                    self.avancar();
                    let simbolo = self.espera_identificador()?;
                    Ok(Expressao::CaminhoModulo { modulo: nome, simbolo })
                } else if self.eh(Token::AbreChave) && self.parece_construcao_estrutura() {
                    // Struct { campo: valor, ... }
                    self.avancar();
                    let mut campos = Vec::new();
                    while !self.eh(Token::FechaChave) {
                        let nome_campo = self.espera_identificador()?;
                        self.espera(Token::DoisPontos)?;
                        let valor = self.parse_expressao()?;
                        campos.push((nome_campo, valor));
                        if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                    }
                    self.espera(Token::FechaChave)?;
                    Ok(Expressao::ConstrucaoEstrutura { nome, campos })
                } else {
                    Ok(Expressao::Identificador(nome))
                }
            }
            Token::AbreParentes => {
                // Expressão agrupada: (expr)
                self.avancar();
                let expr = self.parse_expressao()?;
                self.espera(Token::FechaParentes)?;
                Ok(expr)
            }
            Token::AbreChave => {
                let bloco = self.parse_bloco()?;
                Ok(Expressao::Bloco(bloco))
            }
            Token::Match => {
                self.avancar();
                let expressao = self.parse_expressao()?;
                self.espera(Token::AbreChave)?;
                let mut ramos = Vec::new();
                while !self.eh(Token::FechaChave) {
                    let padrao = self.parse_pattern()?;
                    self.espera(Token::SetaGorda)?;
                    let corpo = self.parse_expressao()?;
                    self.espera(Token::Virgula)?;
                    ramos.push(RamoMatch { padrao, corpo });
                }
                self.espera(Token::FechaChave)?;
                Ok(Expressao::Match { expressao: Box::new(expressao), ramos })
            }
            Token::Try => {
                self.avancar();
                let bloco = self.parse_bloco()?;
                let mut tratamentos = Vec::new();
                while self.eh(Token::Handle) {
                    self.avancar();
                    let padrao = self.parse_pattern()?;
                    self.espera(Token::SetaGorda)?;
                    let corpo = self.parse_bloco()?;
                    tratamentos.push((padrao, corpo));
                }
                let senao = if self.eh(Token::Senao) {
                    self.avancar();
                    Some(self.parse_bloco()?)
                } else {
                    None
                };
                Ok(Expressao::Try { bloco, tratamentos, senao })
            }
            Token::AbreColchete => {
                self.avancar();
                if self.eh(Token::FechaColchete) {
                    // array vazio não tratado
                    return Err("Array vazio não suportado".to_string());
                }
                // Verifica se é [expr; tamanho]
                let primeiro = self.parse_expressao()?;
                if self.eh(Token::PontoEVirgula) {
                    self.avancar();
                    let tamanho = self.parse_expressao()?;
                    self.espera(Token::FechaColchete)?;
                    Ok(Expressao::ArrayRepetido { elemento: Box::new(primeiro), tamanho: Box::new(tamanho) })
                } else {
                    let mut elementos = vec![primeiro];
                    while self.eh(Token::Virgula) {
                        self.avancar();
                        elementos.push(self.parse_expressao()?);
                    }
                    self.espera(Token::FechaColchete)?;
                    Ok(Expressao::ConstrucaoArray { elementos })
                }
            }
            _ => Err(format!("Expressão inesperada: {:?}", self.token_atual().token)),
        }
    }

    fn parse_literal(&mut self) -> Result<Literal, String> {
        let token = self.token_atual().token.clone();
        self.avancar();
        match token {
            Token::NumeroInteiro(n) => Ok(Literal::Inteiro(n)),
            Token::NumeroFlutuante(f) => Ok(Literal::Flutuante(f)),
            Token::Caractere(c) => Ok(Literal::Caractere(c)),
            Token::String(s) => Ok(Literal::Texto(s)),
            Token::Verdadeiro => Ok(Literal::Booleano(true)),
            Token::Falso => Ok(Literal::Booleano(false)),
            Token::Nulo => Ok(Literal::Nulo),
            _ => Err("Esperado um literal".to_string()),
        }
    }

    fn parse_pattern(&mut self) -> Result<Pattern, String> {
        match self.token_atual().token {
            Token::Correspondente => {
                self.avancar();
                Ok(Pattern::Curinga)
            }
            Token::NumeroInteiro(_) | Token::NumeroFlutuante(_) | Token::Caractere(_) |
            Token::String(_) | Token::Verdadeiro | Token::Falso | Token::Nulo => {
                let lit = self.parse_literal()?;
                Ok(Pattern::Literal(lit))
            }
            Token::Identificador(_) => {
                let nome = self.espera_identificador()?;
                if self.eh(Token::AbreParentes) {
                    self.avancar();
                    let mut argumentos = Vec::new();
                    if !self.eh(Token::FechaParentes) {
                        loop {
                            argumentos.push(self.parse_pattern()?);
                            if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                        }
                    }
                    self.espera(Token::FechaParentes)?;
                    Ok(Pattern::ConstrutorEnum { enum_nome: String::new(), variacao: nome, argumentos })
                } else {
                    Ok(Pattern::Identificador(nome))
                }
            }
            Token::AbreParentes => {
                self.avancar();
                let mut padrões = Vec::new();
                while !self.eh(Token::FechaParentes) {
                    padrões.push(self.parse_pattern()?);
                    if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                }
                self.espera(Token::FechaParentes)?;
                Ok(Pattern::Tupla(padrões))
            }
            _ => Err(format!("Padrão inesperado: {:?}", self.token_atual().token)),
        }
    }

    fn parse_bloco(&mut self) -> Result<Bloco, String> {
        self.espera(Token::AbreChave)?;
        let mut comandos = Vec::new();
        while !self.eh(Token::FechaChave) && !self.eh(Token::FimDeArquivo) {
            if self.eh(Token::Let) {
                self.avancar(); // consome 'let'
                let mutavel = if self.eh(Token::Mut) {
                    self.avancar();
                    true
                } else {
                    false
                };
                let nome = self.espera_identificador()?;
                let tipo = if self.eh(Token::DoisPontos) {
                    self.avancar();
                    Some(self.parse_tipo()?)
                } else {
                    None
                };
                self.espera(Token::Atribuicao)?;
                let valor = self.parse_expressao()?;
                self.espera(Token::PontoEVirgula)?;
                comandos.push(Comando::DeclaracaoLocal {
                    mutavel,
                    nome,
                    tipo,
                    valor,
                });
            } else if self.eh(Token::Retorne) {
                comandos.push(self.parse_comando_retorno()?);
            } else if self.eh(Token::Enquanto) {
                comandos.push(self.parse_while_comando()?);
            } else if self.eh(Token::Loop) {
                comandos.push(self.parse_loop_comando()?);
            } else if self.eh(Token::Pausa) {
                // `break;` interrompe o laço mais próximo.
                self.avancar();
                self.espera(Token::PontoEVirgula)?;
                comandos.push(Comando::Quebra);
            } else if self.eh(Token::Continue) {
                // `continue;` pula para a próxima iteração do laço.
                self.avancar();
                self.espera(Token::PontoEVirgula)?;
                comandos.push(Comando::Continuar);
            } else {
                comandos.push(Comando::Expressao(self.parse_expressao()?));
                if self.eh(Token::PontoEVirgula) {
                    self.avancar();
                }
            }
        }
        self.espera(Token::FechaChave)?;
        Ok(Bloco { comandos })
    }

    fn parse_while_comando(&mut self) -> Result<Comando, String> {
        self.avancar(); // consome 'while'
        let condicao = self.parse_expressao()?;
        let corpo = self.parse_bloco()?;
        Ok(Comando::While { condicao, corpo })
    }

    fn parse_loop_comando(&mut self) -> Result<Comando, String> {
        self.avancar(); // consome 'loop'
        let corpo = self.parse_bloco()?;
        Ok(Comando::Loop { corpo })
    }

    fn parse_tipo(&mut self) -> Result<Tipo, String> {
        match self.token_atual().token {
            Token::Identificador(ref n) => {
                let nome = n.clone();
                self.avancar();
                match nome.as_str() {
                    "i8" => Ok(Tipo::Primitivo(TipoPrimitivo::I8)),
                    "i16" => Ok(Tipo::Primitivo(TipoPrimitivo::I16)),
                    "i32" => Ok(Tipo::Primitivo(TipoPrimitivo::I32)),
                    "i64" => Ok(Tipo::Primitivo(TipoPrimitivo::I64)),
                    "u8" => Ok(Tipo::Primitivo(TipoPrimitivo::U8)),
                    "u16" => Ok(Tipo::Primitivo(TipoPrimitivo::U16)),
                    "u32" => Ok(Tipo::Primitivo(TipoPrimitivo::U32)),
                    "u64" => Ok(Tipo::Primitivo(TipoPrimitivo::U64)),
                    "f32" => Ok(Tipo::Primitivo(TipoPrimitivo::F32)),
                    "f64" => Ok(Tipo::Primitivo(TipoPrimitivo::F64)),
                    "bool" => Ok(Tipo::Primitivo(TipoPrimitivo::Bool)),
                    "char" => Ok(Tipo::Primitivo(TipoPrimitivo::Char)),
                    "string" => Ok(Tipo::Primitivo(TipoPrimitivo::String)),
                    "Null" => Ok(Tipo::Primitivo(TipoPrimitivo::Nulo)),
                    "Unit" => Ok(Tipo::Primitivo(TipoPrimitivo::Unidade)),
                    "Vec" => {
                        self.espera(Token::Menor)?;
                        let interno = self.parse_tipo()?;
                        self.espera(Token::Maior)?;
                        Ok(Tipo::Vetor(Box::new(interno)))
                    }
                    "Chan" => {
                        self.espera(Token::Menor)?;
                        let interno = self.parse_tipo()?;
                        self.espera(Token::Maior)?;
                        Ok(Tipo::Canal(Box::new(interno)))
                    }
                    "Result" => {
                        self.espera(Token::Menor)?;
                        let t = self.parse_tipo()?;
                        self.espera(Token::Virgula)?;
                        let e = self.parse_tipo()?;
                        self.espera(Token::Maior)?;
                        Ok(Tipo::Resultado(Box::new(t), Box::new(e)))
                    }
                    "Option" => {
                        self.espera(Token::Menor)?;
                        let t = self.parse_tipo()?;
                        self.espera(Token::Maior)?;
                        Ok(Tipo::Opcao(Box::new(t)))
                    }
                    "Future" => {
                        self.espera(Token::Menor)?;
                        let t = self.parse_tipo()?;
                        self.espera(Token::Maior)?;
                        Ok(Tipo::Futuro(Box::new(t)))
                    }
                    "dyn" => {
                        let trait_nome = self.espera_identificador()?;
                        Ok(Tipo::Dinamico(trait_nome))
                    }
                    _ => {
                        let tipo_base = Tipo::Nomeado(nome.clone());
                        // Suporte a genéricos em tipos nomeados: Caixa<i32>, Resultado<i32, string>
                        if self.eh(Token::Menor) {
                            self.avancar();
                            let mut args = Vec::new();
                            while !self.eh(Token::Maior) {
                                args.push(self.parse_tipo()?);
                                if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                            }
                            self.espera(Token::Maior)?;
                            // Para simplicidade, retorna o tipo base com genéricos
                            return Ok(tipo_base);
                        }
                        Ok(tipo_base)
                    }
                }
            }
            Token::Fn => {
                // Tipo de função: `fn(T1, T2): TRet` (v0.21.0 — parâmetros
                // e retornos de ordem superior com closures). Retorno
                // opcional (Unit por padrão), como nas lambdas.
                self.avancar(); // 'fn'
                self.espera(Token::AbreParentes)?;
                let mut params = Vec::new();
                if !self.eh(Token::FechaParentes) {
                    loop {
                        params.push(self.parse_tipo()?);
                        if self.eh(Token::Virgula) { self.avancar(); } else { break; }
                    }
                }
                self.espera(Token::FechaParentes)?;
                let retorno = if self.eh(Token::DoisPontos) {
                    self.avancar();
                    self.parse_tipo()?
                } else {
                    Tipo::Primitivo(TipoPrimitivo::Unidade)
                };
                Ok(Tipo::Funcao(params, Box::new(retorno)))
            }
            Token::AbreColchete => {
                self.avancar();
                let elemento = self.parse_tipo()?;
                self.espera(Token::PontoEVirgula)?;
                let tamanho = self.parse_expressao()?;
                self.espera(Token::FechaColchete)?;
                Ok(Tipo::Array { elemento: Box::new(elemento), tamanho })
            }
            Token::Vezes => {
                // Suporte a ponteiros para FFI com C: *T, *const T ou *mut T
                self.avancar(); // consome '*'
                
                // Verifica se é *const T ou *mut T
                let mut mutavel = false;
                let proximo = self.token_atual().token.clone();
                match proximo {
                    Token::Identificador(n) if n == "const" || n == "mut" => {
                        self.avancar(); // consome 'const' ou 'mut'
                        mutavel = n == "mut";
                    }
                    Token::Const => {
                        self.avancar(); // consome 'const'
                    }
                    Token::Mut => {
                        self.avancar(); // consome 'mut'
                        mutavel = true;
                    }
                    _ => {}
                }
                
                let tipo_interno = self.parse_tipo()?;
                Ok(Tipo::Ponteiro(Box::new(tipo_interno)))
            }
            _ => Err(format!("Tipo inesperado: {:?}", self.token_atual().token)),
        }
    }

    // --------- Helpers ---------

    /// Decide se o `{` atual inicia uma construção de estrutura (`Nome { campo: valor }`)
    /// em vez de um bloco de comando (ex.: `if condicao { ... }`).
    /// Só trata como estrutura quando o token seguinte é `}` ou `identificador :`.
    fn parece_construcao_estrutura(&self) -> bool {
        match self.tokens.get(self.posicao + 1).map(|t| &t.token) {
            Some(Token::FechaChave) => true,
            Some(Token::Identificador(_)) => matches!(
                self.tokens.get(self.posicao + 2).map(|t| &t.token),
                Some(Token::DoisPontos)
            ),
            _ => false,
        }
    }

    fn token_atual(&self) -> &TokenComSpan {
        self.tokens.get(self.posicao).unwrap_or(&TokenComSpan {
            token: Token::FimDeArquivo,
            span: crate::lexer::Span { linha: 0, coluna: 0 },
        })
    }

    fn eh(&self, token: Token) -> bool {
        matches!(&self.token_atual().token, t if std::mem::discriminant(t) == std::mem::discriminant(&token))
    }

    fn avanca(&mut self) {
        if self.posicao < self.tokens.len() {
            self.posicao += 1;
        }
    }

    // alias para avançar (usado acima por engano em alguns lugares)
    fn avancar(&mut self) { self.avanca(); }

    fn espera(&mut self, esperado: Token) -> Result<(), String> {
        if self.eh(esperado.clone()) {
            self.avancar();
            Ok(())
        } else {
            Err(format!("Esperado {:?}, encontrado {:?}", esperado, self.token_atual().token))
        }
    }

    fn espera_identificador(&mut self) -> Result<String, String> {
        match &self.token_atual().token {
            Token::Identificador(nome) => {
                let n = nome.clone();
                self.avancar();
                Ok(n)
            }
            _ => Err(format!("Esperado identificador, encontrado {:?}", self.token_atual().token)),
        }
    }
}

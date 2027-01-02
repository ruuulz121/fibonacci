//! Serialização binária da AST para o cache incremental de módulos.
//!
//! Formato próprio, sem dependências externas: uma sequência de tags de 1 byte
//! precedidas por inteiros little-endian e strings com prefixo de comprimento.
//! A versão do formato é validada pelo cabeçalho `FIBAST01`.

use crate::ast::*;

const MAGICO: &[u8; 8] = b"FIBAST01";

struct Escritor {
    bytes: Vec<u8>,
}

impl Escritor {
    fn novo() -> Self {
        let mut bytes = Vec::with_capacity(4096);
        bytes.extend_from_slice(MAGICO);
        Self { bytes }
    }

    fn u8(&mut self, v: u8) {
        self.bytes.push(v);
    }

    fn bool(&mut self, v: bool) {
        self.u8(if v { 1 } else { 0 });
    }

    fn u32(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    fn i64(&mut self, v: i64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    fn f64(&mut self, v: f64) {
        self.bytes.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    fn texto(&mut self, s: &str) {
        let b = s.as_bytes();
        self.u32(b.len() as u32);
        self.bytes.extend_from_slice(b);
    }

    fn opcao_texto(&mut self, o: &Option<String>) {
        match o {
            Some(s) => {
                self.bool(true);
                self.texto(s);
            }
            None => self.bool(false),
        }
    }

    fn lista<T, F>(&mut self, itens: &[T], mut f: F)
    where
        F: FnMut(&mut Self, &T),
    {
        self.u32(itens.len() as u32);
        for item in itens {
            f(self, item);
        }
    }

    fn opcao<T, F>(&mut self, item: &Option<T>, mut f: F)
    where
        F: FnMut(&mut Self, &T),
    {
        match item {
            Some(v) => {
                self.bool(true);
                f(self, v);
            }
            None => self.bool(false),
        }
    }
}

struct Leitor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Leitor<'a> {
    fn novo(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() < MAGICO.len() || &bytes[..MAGICO.len()] != MAGICO {
            return Err("cache de AST inválido ou versão incompatível".to_string());
        }
        Ok(Self { bytes, pos: MAGICO.len() })
    }

    fn tomar(&mut self, n: usize) -> Result<&'a [u8], String> {
        let fim = self.pos.checked_add(n).ok_or("cache de AST corrompido")?;
        if fim > self.bytes.len() {
            return Err("cache de AST truncado".to_string());
        }
        let fatia = &self.bytes[self.pos..fim];
        self.pos = fim;
        Ok(fatia)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.tomar(1)?[0])
    }

    fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.tomar(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i64(&mut self) -> Result<i64, String> {
        let b = self.tomar(8)?;
        Ok(i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    fn f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_bits(self.i64()? as u64))
    }

    fn texto(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        let b = self.tomar(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| "cache de AST com UTF-8 inválido".to_string())
    }

    fn opcao_texto(&mut self) -> Result<Option<String>, String> {
        if self.bool()? { Ok(Some(self.texto()?)) } else { Ok(None) }
    }

    fn lista<T, F>(&mut self, mut f: F) -> Result<Vec<T>, String>
    where
        F: FnMut(&mut Self) -> Result<T, String>,
    {
        let n = self.u32()? as usize;
        if n > 1_000_000 {
            return Err("cache de AST com lista absurda".to_string());
        }
        let mut itens = Vec::with_capacity(n);
        for _ in 0..n {
            itens.push(f(self)?);
        }
        Ok(itens)
    }

    fn opcao<T, F>(&mut self, mut f: F) -> Result<Option<T>, String>
    where
        F: FnMut(&mut Self) -> Result<T, String>,
    {
        if self.bool()? { Ok(Some(f(self)?)) } else { Ok(None) }
    }
}

// --------- Tipos e primitivos ---------

fn escrever_tipo_prim(e: &mut Escritor, t: &TipoPrimitivo) {
    let tag = match t {
        TipoPrimitivo::I8 => 0, TipoPrimitivo::I16 => 1, TipoPrimitivo::I32 => 2,
        TipoPrimitivo::I64 => 3, TipoPrimitivo::U8 => 4, TipoPrimitivo::U16 => 5,
        TipoPrimitivo::U32 => 6, TipoPrimitivo::U64 => 7, TipoPrimitivo::F32 => 8,
        TipoPrimitivo::F64 => 9, TipoPrimitivo::Bool => 10, TipoPrimitivo::Char => 11,
        TipoPrimitivo::String => 12, TipoPrimitivo::Nulo => 13, TipoPrimitivo::Unidade => 14,
    };
    e.u8(tag);
}

fn ler_tipo_prim(l: &mut Leitor) -> Result<TipoPrimitivo, String> {
    Ok(match l.u8()? {
        0 => TipoPrimitivo::I8, 1 => TipoPrimitivo::I16, 2 => TipoPrimitivo::I32,
        3 => TipoPrimitivo::I64, 4 => TipoPrimitivo::U8, 5 => TipoPrimitivo::U16,
        6 => TipoPrimitivo::U32, 7 => TipoPrimitivo::U64, 8 => TipoPrimitivo::F32,
        9 => TipoPrimitivo::F64, 10 => TipoPrimitivo::Bool, 11 => TipoPrimitivo::Char,
        12 => TipoPrimitivo::String, 13 => TipoPrimitivo::Nulo, 14 => TipoPrimitivo::Unidade,
        t => return Err(format!("tipo primitivo desconhecido no cache: {}", t)),
    })
}

fn escrever_tipo(e: &mut Escritor, t: &Tipo) {
    match t {
        Tipo::Primitivo(p) => { e.u8(0); escrever_tipo_prim(e, p); }
        Tipo::Nomeado(n) => { e.u8(1); e.texto(n); }
        Tipo::Generico(n) => { e.u8(2); e.texto(n); }
        Tipo::Array { elemento, tamanho } => {
            e.u8(3); escrever_tipo(e, elemento); escrever_expressao(e, tamanho);
        }
        Tipo::Vetor(t) => { e.u8(4); escrever_tipo(e, t); }
        Tipo::Tupla(ts) => { e.u8(5); e.lista(ts, escrever_tipo); }
        Tipo::Funcao(args, ret) => {
            e.u8(6); e.lista(args, escrever_tipo); escrever_tipo(e, ret);
        }
        Tipo::Canal(t) => { e.u8(7); escrever_tipo(e, t); }
        Tipo::Resultado(ok, err) => {
            e.u8(8); escrever_tipo(e, ok); escrever_tipo(e, err);
        }
        Tipo::Opcao(t) => { e.u8(9); escrever_tipo(e, t); }
        Tipo::Futuro(t) => { e.u8(10); escrever_tipo(e, t); }
        Tipo::Dinamico(n) => { e.u8(11); e.texto(n); }
        Tipo::Ponteiro(t) => { e.u8(12); escrever_tipo(e, t); }
    }
}

fn ler_tipo(l: &mut Leitor) -> Result<Tipo, String> {
    Ok(match l.u8()? {
        0 => Tipo::Primitivo(ler_tipo_prim(l)?),
        1 => Tipo::Nomeado(l.texto()?),
        2 => Tipo::Generico(l.texto()?),
        3 => Tipo::Array {
            elemento: Box::new(ler_tipo(l)?),
            tamanho: ler_expressao(l)?,
        },
        4 => Tipo::Vetor(Box::new(ler_tipo(l)?)),
        5 => Tipo::Tupla(l.lista(ler_tipo)?),
        6 => Tipo::Funcao(l.lista(ler_tipo)?, Box::new(ler_tipo(l)?)),
        7 => Tipo::Canal(Box::new(ler_tipo(l)?)),
        8 => Tipo::Resultado(Box::new(ler_tipo(l)?), Box::new(ler_tipo(l)?)),
        9 => Tipo::Opcao(Box::new(ler_tipo(l)?)),
        10 => Tipo::Futuro(Box::new(ler_tipo(l)?)),
        11 => Tipo::Dinamico(l.texto()?),
        12 => Tipo::Ponteiro(Box::new(ler_tipo(l)?)),
        t => return Err(format!("tag de tipo desconhecida no cache: {}", t)),
    })
}

fn escrever_op_bin(e: &mut Escritor, op: &OperadorBinario) {
    let tag = match op {
        OperadorBinario::Mais => 0, OperadorBinario::Menos => 1,
        OperadorBinario::Vezes => 2, OperadorBinario::Divisao => 3,
        OperadorBinario::Modulo => 4, OperadorBinario::Igual => 5,
        OperadorBinario::Diferente => 6, OperadorBinario::Menor => 7,
        OperadorBinario::Maior => 8, OperadorBinario::MenorIgual => 9,
        OperadorBinario::MaiorIgual => 10, OperadorBinario::E => 11,
        OperadorBinario::Ou => 12,
    };
    e.u8(tag);
}

fn ler_op_bin(l: &mut Leitor) -> Result<OperadorBinario, String> {
    Ok(match l.u8()? {
        0 => OperadorBinario::Mais, 1 => OperadorBinario::Menos,
        2 => OperadorBinario::Vezes, 3 => OperadorBinario::Divisao,
        4 => OperadorBinario::Modulo, 5 => OperadorBinario::Igual,
        6 => OperadorBinario::Diferente, 7 => OperadorBinario::Menor,
        8 => OperadorBinario::Maior, 9 => OperadorBinario::MenorIgual,
        10 => OperadorBinario::MaiorIgual, 11 => OperadorBinario::E,
        12 => OperadorBinario::Ou,
        t => return Err(format!("operador binário desconhecido no cache: {}", t)),
    })
}

fn escrever_op_un(e: &mut Escritor, op: &OperadorUnario) {
    let tag = match op {
        OperadorUnario::Nao => 0, OperadorUnario::Menos => 1,
        OperadorUnario::Mais => 2, OperadorUnario::Esperar => 3,
        OperadorUnario::Enviar => 4, OperadorUnario::Receber => 5,
    };
    e.u8(tag);
}

fn ler_op_un(l: &mut Leitor) -> Result<OperadorUnario, String> {
    Ok(match l.u8()? {
        0 => OperadorUnario::Nao, 1 => OperadorUnario::Menos,
        2 => OperadorUnario::Mais, 3 => OperadorUnario::Esperar,
        4 => OperadorUnario::Enviar, 5 => OperadorUnario::Receber,
        t => return Err(format!("operador unário desconhecido no cache: {}", t)),
    })
}

fn escrever_literal(e: &mut Escritor, lit: &Literal) {
    match lit {
        Literal::Inteiro(n) => { e.u8(0); e.i64(*n); }
        Literal::Flutuante(f) => { e.u8(1); e.f64(*f); }
        Literal::Caractere(c) => { e.u8(2); e.u32(*c as u32); }
        Literal::Texto(s) => { e.u8(3); e.texto(s); }
        Literal::Booleano(b) => { e.u8(4); e.bool(*b); }
        Literal::Nulo => e.u8(5),
    }
}

fn ler_literal(l: &mut Leitor) -> Result<Literal, String> {
    Ok(match l.u8()? {
        0 => Literal::Inteiro(l.i64()?),
        1 => Literal::Flutuante(l.f64()?),
        2 => {
            let code = l.u32()?;
            Literal::Caractere(char::from_u32(code).ok_or("caractere inválido no cache")?)
        }
        3 => Literal::Texto(l.texto()?),
        4 => Literal::Booleano(l.bool()?),
        5 => Literal::Nulo,
        t => return Err(format!("literal desconhecido no cache: {}", t)),
    })
}

fn escrever_pattern(e: &mut Escritor, p: &Pattern) {
    match p {
        Pattern::Literal(lit) => { e.u8(0); escrever_literal(e, lit); }
        Pattern::Identificador(n) => { e.u8(1); e.texto(n); }
        Pattern::Curinga => e.u8(2),
        Pattern::Tupla(ps) => { e.u8(3); e.lista(ps, escrever_pattern); }
        Pattern::ConstrutorEnum { enum_nome, variacao, argumentos } => {
            e.u8(4); e.texto(enum_nome); e.texto(variacao);
            e.lista(argumentos, escrever_pattern);
        }
    }
}

fn ler_pattern(l: &mut Leitor) -> Result<Pattern, String> {
    Ok(match l.u8()? {
        0 => Pattern::Literal(ler_literal(l)?),
        1 => Pattern::Identificador(l.texto()?),
        2 => Pattern::Curinga,
        3 => Pattern::Tupla(l.lista(ler_pattern)?),
        4 => Pattern::ConstrutorEnum {
            enum_nome: l.texto()?,
            variacao: l.texto()?,
            argumentos: l.lista(ler_pattern)?,
        },
        t => return Err(format!("pattern desconhecido no cache: {}", t)),
    })
}

fn escrever_parametros(e: &mut Escritor, ps: &[(String, Tipo)]) {
    e.lista(ps, |e, (n, t)| {
        e.texto(n);
        escrever_tipo(e, t);
    });
}

fn ler_parametros(l: &mut Leitor) -> Result<Vec<(String, Tipo)>, String> {
    l.lista(|l| Ok((l.texto()?, ler_tipo(l)?)))
}

fn escrever_opcao_tipo(e: &mut Escritor, t: &Option<Tipo>) {
    e.opcao(t, escrever_tipo);
}

fn ler_opcao_tipo(l: &mut Leitor) -> Result<Option<Tipo>, String> {
    l.opcao(ler_tipo)
}

// --------- Blocos, comandos e expressões ---------

fn escrever_bloco(e: &mut Escritor, b: &Bloco) {
    e.lista(&b.comandos, escrever_comando);
}

fn ler_bloco(l: &mut Leitor) -> Result<Bloco, String> {
    Ok(Bloco { comandos: l.lista(ler_comando)? })
}

fn escrever_comando(e: &mut Escritor, c: &Comando) {
    match c {
        Comando::DeclaracaoLocal { mutavel, nome, tipo, valor } => {
            e.u8(0); e.bool(*mutavel); e.texto(nome);
            e.opcao(tipo, escrever_tipo);
            escrever_expressao(e, valor);
        }
        Comando::Expressao(expr) => { e.u8(1); escrever_expressao(e, expr); }
        Comando::While { condicao, corpo } => {
            e.u8(2); escrever_expressao(e, condicao); escrever_bloco(e, corpo);
        }
        Comando::Loop { corpo } => { e.u8(3); escrever_bloco(e, corpo); }
        Comando::Quebra => e.u8(4),
        Comando::Continuar => e.u8(5),
    }
}

fn ler_comando(l: &mut Leitor) -> Result<Comando, String> {
    Ok(match l.u8()? {
        0 => Comando::DeclaracaoLocal {
            mutavel: l.bool()?,
            nome: l.texto()?,
            tipo: l.opcao(ler_tipo)?,
            valor: ler_expressao(l)?,
        },
        1 => Comando::Expressao(ler_expressao(l)?),
        2 => Comando::While { condicao: ler_expressao(l)?, corpo: ler_bloco(l)? },
        3 => Comando::Loop { corpo: ler_bloco(l)? },
        4 => Comando::Quebra,
        5 => Comando::Continuar,
        t => return Err(format!("comando desconhecido no cache: {}", t)),
    })
}

fn escrever_expressao(e: &mut Escritor, expr: &Expressao) {
    match expr {
        Expressao::Literal(lit) => { e.u8(0); escrever_literal(e, lit); }
        Expressao::Identificador(n) => { e.u8(1); e.texto(n); }
        Expressao::Chamada { funcao, argumentos } => {
            e.u8(2); escrever_expressao(e, funcao);
            e.lista(argumentos, escrever_expressao);
        }
        Expressao::Metodo { objeto, metodo, argumentos } => {
            e.u8(3); escrever_expressao(e, objeto); e.texto(metodo);
            e.lista(argumentos, escrever_expressao);
        }
        Expressao::Campo { objeto, campo } => {
            e.u8(4); escrever_expressao(e, objeto); e.texto(campo);
        }
        Expressao::Indexacao { objeto, indice } => {
            e.u8(5); escrever_expressao(e, objeto); escrever_expressao(e, indice);
        }
        Expressao::Bloco(b) => { e.u8(6); escrever_bloco(e, b); }
        Expressao::Atribuicao { alvo, valor } => {
            e.u8(7); e.texto(alvo); escrever_expressao(e, valor);
        }
        Expressao::AtribuicaoComposta { operador, alvo, valor } => {
            e.u8(8); escrever_op_bin(e, operador); e.texto(alvo);
            escrever_expressao(e, valor);
        }
        Expressao::Binario { esquerda, operador, direita } => {
            e.u8(9); escrever_expressao(e, esquerda); escrever_op_bin(e, operador);
            escrever_expressao(e, direita);
        }
        Expressao::Unario { operador, operando } => {
            e.u8(10); escrever_op_un(e, operador); escrever_expressao(e, operando);
        }
        Expressao::If { condicao, entao, senao } => {
            e.u8(11); escrever_expressao(e, condicao); escrever_bloco(e, entao);
            e.opcao(senao, escrever_bloco);
        }
        Expressao::Match { expressao, ramos } => {
            e.u8(12); escrever_expressao(e, expressao);
            e.lista(ramos, |e, r| {
                escrever_pattern(e, &r.padrao);
                escrever_expressao(e, &r.corpo);
            });
        }
        Expressao::Try { bloco, tratamentos, senao } => {
            e.u8(13); escrever_bloco(e, bloco);
            e.lista(tratamentos, |e, (p, b)| {
                escrever_pattern(e, p);
                escrever_bloco(e, b);
            });
            e.opcao(senao, escrever_bloco);
        }
        Expressao::PropagarErro(inner) => { e.u8(14); escrever_expressao(e, inner); }
        Expressao::ConstrucaoEstrutura { nome, campos } => {
            e.u8(15); e.texto(nome);
            e.lista(campos, |e, (n, v)| { e.texto(n); escrever_expressao(e, v); });
        }
        Expressao::ConstrucaoArray { elementos } => {
            e.u8(16); e.lista(elementos, escrever_expressao);
        }
        Expressao::ArrayRepetido { elemento, tamanho } => {
            e.u8(17); escrever_expressao(e, elemento); escrever_expressao(e, tamanho);
        }
        Expressao::ConstrucaoEnum { enum_nome, variacao, argumentos } => {
            e.u8(18); e.texto(enum_nome); e.texto(variacao);
            e.lista(argumentos, escrever_expressao);
        }
        Expressao::Esperar(inner) => { e.u8(19); escrever_expressao(e, inner); }
        Expressao::EnviarCanal(inner) => { e.u8(20); escrever_expressao(e, inner); }
        Expressao::ReceberCanal(inner) => { e.u8(21); escrever_expressao(e, inner); }
        Expressao::CaminhoModulo { modulo, simbolo } => {
            e.u8(22); e.texto(modulo); e.texto(simbolo);
        }
        Expressao::Retorno { valor } => {
            e.u8(23); e.opcao(valor, |e, v| escrever_expressao(e, v));
        }
        Expressao::Fechamento { parametros, retorno, corpo, assincrono } => {
            e.u8(24);
            escrever_parametros(e, parametros);
            match retorno {
                Some(t) => { e.u8(1); escrever_tipo(e, t); }
                None => { e.u8(0); }
            }
            // v0.29.0: flag async (após o retorno, antes do corpo).
            e.u8(if *assincrono { 1 } else { 0 });
            escrever_bloco(e, corpo);
        }
        Expressao::Spawn { nome, argumentos } => {
            e.u8(25); e.texto(nome);
            e.lista(argumentos, escrever_expressao);
        }
    }
}

fn ler_expressao(l: &mut Leitor) -> Result<Expressao, String> {
    Ok(match l.u8()? {
        0 => Expressao::Literal(ler_literal(l)?),
        1 => Expressao::Identificador(l.texto()?),
        2 => Expressao::Chamada {
            funcao: Box::new(ler_expressao(l)?),
            argumentos: l.lista(ler_expressao)?,
        },
        3 => Expressao::Metodo {
            objeto: Box::new(ler_expressao(l)?),
            metodo: l.texto()?,
            argumentos: l.lista(ler_expressao)?,
        },
        4 => Expressao::Campo {
            objeto: Box::new(ler_expressao(l)?),
            campo: l.texto()?,
        },
        5 => Expressao::Indexacao {
            objeto: Box::new(ler_expressao(l)?),
            indice: Box::new(ler_expressao(l)?),
        },
        6 => Expressao::Bloco(ler_bloco(l)?),
        7 => Expressao::Atribuicao { alvo: l.texto()?, valor: Box::new(ler_expressao(l)?) },
        8 => Expressao::AtribuicaoComposta {
            operador: ler_op_bin(l)?,
            alvo: l.texto()?,
            valor: Box::new(ler_expressao(l)?),
        },
        9 => Expressao::Binario {
            esquerda: Box::new(ler_expressao(l)?),
            operador: ler_op_bin(l)?,
            direita: Box::new(ler_expressao(l)?),
        },
        10 => Expressao::Unario {
            operador: ler_op_un(l)?,
            operando: Box::new(ler_expressao(l)?),
        },
        11 => Expressao::If {
            condicao: Box::new(ler_expressao(l)?),
            entao: ler_bloco(l)?,
            senao: l.opcao(ler_bloco)?,
        },
        12 => Expressao::Match {
            expressao: Box::new(ler_expressao(l)?),
            ramos: l.lista(|l| Ok(RamoMatch {
                padrao: ler_pattern(l)?,
                corpo: ler_expressao(l)?,
            }))?,
        },
        13 => Expressao::Try {
            bloco: ler_bloco(l)?,
            tratamentos: l.lista(|l| Ok((ler_pattern(l)?, ler_bloco(l)?)))?,
            senao: l.opcao(ler_bloco)?,
        },
        14 => Expressao::PropagarErro(Box::new(ler_expressao(l)?)),
        15 => Expressao::ConstrucaoEstrutura {
            nome: l.texto()?,
            campos: l.lista(|l| Ok((l.texto()?, ler_expressao(l)?)))?,
        },
        16 => Expressao::ConstrucaoArray { elementos: l.lista(ler_expressao)? },
        17 => Expressao::ArrayRepetido {
            elemento: Box::new(ler_expressao(l)?),
            tamanho: Box::new(ler_expressao(l)?),
        },
        18 => Expressao::ConstrucaoEnum {
            enum_nome: l.texto()?,
            variacao: l.texto()?,
            argumentos: l.lista(ler_expressao)?,
        },
        19 => Expressao::Esperar(Box::new(ler_expressao(l)?)),
        20 => Expressao::EnviarCanal(Box::new(ler_expressao(l)?)),
        21 => Expressao::ReceberCanal(Box::new(ler_expressao(l)?)),
        22 => Expressao::CaminhoModulo { modulo: l.texto()?, simbolo: l.texto()? },
        23 => Expressao::Retorno { valor: l.opcao(ler_expressao)?.map(Box::new) },
        24 => Expressao::Fechamento {
            parametros: ler_parametros(l)?,
            retorno: ler_opcao_tipo(l)?.map(Box::new),
            // v0.29.0: flag async (gravada após o retorno, antes do corpo).
            assincrono: l.u8()? == 1,
            corpo: ler_bloco(l)?,
        },
        25 => Expressao::Spawn {
            nome: l.texto()?,
            argumentos: l.lista(ler_expressao)?,
        },
        t => return Err(format!("expressão desconhecida no cache: {}", t)),
    })
}

// --------- Declarações de nível superior ---------

fn escrever_assinatura(e: &mut Escritor, m: &AssinaturaMetodo) {
    e.texto(&m.nome);
    escrever_parametros(e, &m.parametros);
    escrever_opcao_tipo(e, &m.retorno);
}

fn ler_assinatura(l: &mut Leitor) -> Result<AssinaturaMetodo, String> {
    Ok(AssinaturaMetodo {
        nome: l.texto()?,
        parametros: ler_parametros(l)?,
        retorno: ler_opcao_tipo(l)?,
    })
}

fn escrever_decl_funcao(e: &mut Escritor, f: &DeclFuncao) {
    e.bool(f.assincrono);
    e.texto(&f.nome);
    escrever_parametros(e, &f.parametros);
    escrever_opcao_tipo(e, &f.retorno);
    escrever_bloco(e, &f.corpo);
}

fn ler_decl_funcao(l: &mut Leitor) -> Result<DeclFuncao, String> {
    Ok(DeclFuncao {
        assincrono: l.bool()?,
        nome: l.texto()?,
        parametros: ler_parametros(l)?,
        retorno: ler_opcao_tipo(l)?,
        corpo: ler_bloco(l)?,
    })
}

fn escrever_declaracao(e: &mut Escritor, d: &Declaracao) {
    match d {
        Declaracao::VariavelGlobal { publico, mutavel, nome, tipo, valor } => {
            e.u8(0); e.bool(*publico); e.bool(*mutavel); e.texto(nome);
            escrever_tipo(e, tipo); escrever_expressao(e, valor);
        }
        Declaracao::Constante { publico, nome, tipo, valor } => {
            e.u8(1); e.bool(*publico); e.texto(nome);
            escrever_tipo(e, tipo); escrever_expressao(e, valor);
        }
        Declaracao::Funcao { publico, assincrono, nome, parametros_tipo, parametros, retorno, corpo } => {
            e.u8(2); e.bool(*publico); e.bool(*assincrono); e.texto(nome);
            e.lista(parametros_tipo, |e, (n, t)| { e.texto(n); escrever_tipo(e, t); });
            escrever_parametros(e, parametros);
            escrever_opcao_tipo(e, retorno);
            escrever_bloco(e, corpo);
        }
        Declaracao::Estrutura { publico, nome, parametros_tipo, campos } => {
            e.u8(3); e.bool(*publico); e.texto(nome);
            e.lista(parametros_tipo, |e, (n, t)| { e.texto(n); escrever_tipo(e, t); });
            escrever_parametros(e, campos);
        }
        Declaracao::Enumeracao { publico, nome, parametros_tipo, variacoes } => {
            e.u8(4); e.bool(*publico); e.texto(nome);
            e.lista(parametros_tipo, |e, (n, t)| { e.texto(n); escrever_tipo(e, t); });
            e.lista(variacoes, |e, v| {
                e.texto(&v.nome);
                e.lista(&v.tipos, escrever_tipo);
            });
        }
        Declaracao::TipoAlias { nome, tipo } => {
            e.u8(5); e.texto(nome); escrever_tipo(e, tipo);
        }
        Declaracao::Trait { publico, nome, metodos } => {
            e.u8(6); e.bool(*publico); e.texto(nome);
            e.lista(metodos, escrever_assinatura);
        }
        Declaracao::Impl { tipo_alvo, para_tipo, metodos } => {
            e.u8(7); e.texto(tipo_alvo); e.opcao_texto(para_tipo);
            e.lista(metodos, escrever_decl_funcao);
        }
        Declaracao::Importacao { modulo, simbolos, alias } => {
            e.u8(8); e.texto(modulo);
            e.lista(simbolos, |e, (orig, local)| { e.texto(orig); e.texto(local); });
            e.opcao_texto(alias);
        }
        Declaracao::FuncaoExterna { nome, biblioteca, parametros, retorno, variadica } => {
            e.u8(9); e.texto(nome); e.texto(biblioteca);
            escrever_parametros(e, parametros);
            escrever_opcao_tipo(e, retorno);
            e.bool(*variadica);
        }
    }
}

fn ler_declaracao(l: &mut Leitor) -> Result<Declaracao, String> {
    Ok(match l.u8()? {
        0 => Declaracao::VariavelGlobal {
            publico: l.bool()?, mutavel: l.bool()?, nome: l.texto()?,
            tipo: ler_tipo(l)?, valor: ler_expressao(l)?,
        },
        1 => Declaracao::Constante {
            publico: l.bool()?, nome: l.texto()?,
            tipo: ler_tipo(l)?, valor: ler_expressao(l)?,
        },
        2 => Declaracao::Funcao {
            publico: l.bool()?, assincrono: l.bool()?, nome: l.texto()?,
            parametros_tipo: l.lista(|l| Ok((l.texto()?, ler_tipo(l)?)))?,
            parametros: ler_parametros(l)?,
            retorno: ler_opcao_tipo(l)?,
            corpo: ler_bloco(l)?,
        },
        3 => Declaracao::Estrutura {
            publico: l.bool()?, nome: l.texto()?,
            parametros_tipo: l.lista(|l| Ok((l.texto()?, ler_tipo(l)?)))?,
            campos: ler_parametros(l)?,
        },
        4 => Declaracao::Enumeracao {
            publico: l.bool()?, nome: l.texto()?,
            parametros_tipo: l.lista(|l| Ok((l.texto()?, ler_tipo(l)?)))?,
            variacoes: l.lista(|l| Ok(VariacaoEnum {
                nome: l.texto()?,
                tipos: l.lista(ler_tipo)?,
            }))?,
        },
        5 => Declaracao::TipoAlias { nome: l.texto()?, tipo: ler_tipo(l)? },
        6 => Declaracao::Trait {
            publico: l.bool()?, nome: l.texto()?,
            metodos: l.lista(ler_assinatura)?,
        },
        7 => Declaracao::Impl {
            tipo_alvo: l.texto()?, para_tipo: l.opcao_texto()?,
            metodos: l.lista(ler_decl_funcao)?,
        },
        8 => Declaracao::Importacao {
            modulo: l.texto()?,
            simbolos: l.lista(|l| Ok((l.texto()?, l.texto()?)))?,
            alias: l.opcao_texto()?,
        },
        9 => Declaracao::FuncaoExterna {
            nome: l.texto()?, biblioteca: l.texto()?,
            parametros: ler_parametros(l)?,
            retorno: ler_opcao_tipo(l)?,
            variadica: l.bool()?,
        },
        t => return Err(format!("declaração desconhecida no cache: {}", t)),
    })
}

/// Serializa uma lista de declarações (já resolvidas e manguladas).
pub fn serializar_declaracoes(declaracoes: &[Declaracao]) -> Vec<u8> {
    let mut e = Escritor::novo();
    e.lista(declaracoes, escrever_declaracao);
    e.bytes
}

/// Desserializa uma lista de declarações validando cabeçalho e integridade.
pub fn desserializar_declaracoes(bytes: &[u8]) -> Result<Vec<Declaracao>, String> {
    let mut l = Leitor::novo(bytes)?;
    let declaracoes = l.lista(ler_declaracao)?;
    if l.pos != l.bytes.len() {
        return Err("cache de AST com bytes excedentes".to_string());
    }
    Ok(declaracoes)
}

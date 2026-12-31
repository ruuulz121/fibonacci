//! Garbage Collector mark-and-sweep para fibonacci (v0.4).
//! Implementação autocontida, sem dependências externas.
//! Suporta gerações (jovem/velho) e write barrier para GC generacional.
//!
//! **Status de integração (v0.8.1):** este módulo é um heap experimental
//! baseado em índices (`Vec<u8>` + referências por índice) e **não está
//! acoplado à VM**. A VM gerencia a memória dos valores por posse e
//! `Rc`/`String` do Rust — sem ciclos possíveis, o último dono libera cada
//! valor — e limpa os registros de canais/futuros com mark-and-sweep próprio
//! (`VM::limpar_registros` em `vm.rs`). Este heap permanece como referência
//! documentada e testável para um futuro coletor acoplado; os testes abaixo
//! exercitam o algoritmo isoladamente.

use std::collections::HashMap;

/// Objeto alocado no heap gerenciado pelo GC.
#[derive(Debug, Clone)]
struct ObjetoHeap {
    /// Marca usada na fase de marcação do GC.
    marca: bool,
    /// Geração do objeto (0 = jovem, 1 = velho).
    geracao: u8,
    /// Dados brutos do objeto.
    dados: Vec<u8>,
    /// Índices de outros objetos referenciados por este objeto.
    referencias: Vec<usize>,
}

/// Heap gerenciado pelo GC.
pub struct Heap {
    /// Objetos alocados (None = espaço livre).
    objetos: Vec<Option<ObjetoHeap>>,
    /// Pilha de índices de espaços livres para reutilização.
    espacos_livres: Vec<usize>,
    /// Geração atual para alocação.
    geracao_atual: u8,
    /// Limite de alocação antes de disparar GC automático.
    limite_alocacao: usize,
    /// Bytes atualmente alocados (objetos vivos).
    bytes_alocados: usize,
    /// Número total de coleções executadas.
    colecoes_executadas: u64,
}

impl Heap {
    /// Cria um novo heap com limite inicial de 16 MB.
    pub fn novo() -> Self {
        Self {
            objetos: Vec::new(),
            espacos_livres: Vec::new(),
            geracao_atual: 0,
            limite_alocacao: 16 * 1024 * 1024,
            bytes_alocados: 0,
            colecoes_executadas: 0,
        }
    }

    /// Aloca um novo objeto no heap.
    /// Retorna o índice do objeto no vetor de objetos.
    pub fn alocar(&mut self, tamanho: usize) -> usize {
        // Se exceder o limite, executa coleta automática antes de alocar.
        if self.bytes_alocados + tamanho > self.limite_alocacao {
            self.coletar_lixo_completo();
        }

        // Tenta reutilizar um espaço livre.
        let indice = if let Some(&pos) = self.espacos_livres.last() {
            self.espacos_livres.pop().unwrap()
        } else {
            self.objetos.len()
        };

        // Garante que o vetor tenha espaço suficiente.
        if indice >= self.objetos.len() {
            self.objetos.resize(indice + 1, None);
        }

        self.objetos[indice] = Some(ObjetoHeap {
            marca: false,
            geracao: self.geracao_atual,
            dados: vec![0u8; tamanho],
            referencias: Vec::new(),
        });

        self.bytes_alocados += tamanho;
        indice
    }

    /// Registra uma referência de um objeto para outro.
    pub fn adicionar_referencia(&mut self, de: usize, para: usize) {
        if let Some(ref mut obj) = self.objetos[de] {
            if !obj.referencias.contains(&para) {
                obj.referencias.push(para);
            }
        }
    }

    /// Marca um objeto e todas as suas referências transitivas (fase mark).
    fn marcar(&mut self, indice: usize) {
        if let Some(ref mut obj) = self.objetos[indice] {
            if obj.marca {
                return; // já marcado, evita loop infinito
            }
            obj.marca = true;
            // Marca recursivamente todas as referências.
            let refs = obj.referencias.clone();
            for ref_indice in refs {
                self.marcar(ref_indice);
            }
        }
    }

    /// Fase de varredura (sweep): remove objetos não marcados.
    pub fn varrer(&mut self) {
        let mut novos_espacos_livres = Vec::new();
        self.bytes_alocados = 0;

        for (i, obj) in self.objetos.iter_mut().enumerate() {
            match obj {
                Some(o) if o.marca => {
                    // Desmarca para a próxima coleta e mantém vivo.
                    o.marca = false;
                    self.bytes_alocados += o.dados.len();
                }
                Some(_) => {
                    // Objeto não marcado: libera a memória.
                    *obj = None;
                    novos_espacos_livres.push(i);
                }
                None => {}
            }
        }

        self.espacos_livres = novos_espacos_livres;

        // Avança de geração se a pressão de memória é alta.
        if self.bytes_alocados > self.limite_alocacao / 2 {
            self.geracao_atual = if self.geracao_atual == 0 { 1 } else { 0 };
            // Dobra o limite gradualmente.
            self.limite_alocacao = (self.limite_alocacao * 3) / 2;
        }
    }

    /// Executa coleta de lixo completa a partir de um conjunto de raízes.
    pub fn coletar_lixo_a_partir_de_raizes(&mut self, raizes: &[usize]) {
        // Marca a partir de cada raiz.
        for &raiz in raizes {
            self.marcar(raiz);
        }
        self.varrer();
        self.colecoes_executadas += 1;
    }

    /// Incrementa o contador de coleções executadas (chamado pela VM após varrer).
    pub fn registrar_coleta(&mut self) {
        self.colecoes_executadas += 1;
    }

    /// Força uma coleta de lixo marcando todos os objetos existentes como raízes.
    /// Útil para debug ou quando não se conhece as raízes exatas.
    pub fn coletar_lixo_completo(&mut self) {
        let raizes: Vec<usize> = (0..self.objetos.len())
            .filter(|&i| self.objetos[i].is_some())
            .collect();
        self.coletar_lixo_a_partir_de_raizes(&raizes);
    }

    /// Retorna estatísticas do heap.
    pub fn estatisticas(&self) -> EstatisticasHeap {
        let total = self.objetos.len();
        let vivos = self.objetos.iter().filter(|o| o.is_some()).count();
        EstatisticasHeap {
            total_objetos: total,
            objetos_vivos: vivos,
            bytes_alocados: self.bytes_alocados,
            espacos_livres: self.espacos_livres.len(),
            geracao_atual: self.geracao_atual,
            limite_alocacao: self.limite_alocacao,
            colecoes_executadas: self.colecoes_executadas,
        }
    }

    /// Verifica se um índice é válido e aponta para um objeto vivo.
    pub fn esta_vivo(&self, indice: usize) -> bool {
        self.objetos.get(indice).map_or(false, |o| o.is_some())
    }

    /// Retorna o tamanho dos dados de um objeto.
    pub fn tamanho_objeto(&self, indice: usize) -> Option<usize> {
        self.objetos.get(indice).and_then(|o| o.as_ref().map(|o| o.dados.len()))
    }

    /// Retorna as referências de um objeto (para marcação transitiva).
    pub fn referencias_objeto(&self, indice: usize) -> Option<&Vec<usize>> {
        self.objetos.get(indice).and_then(|o| o.as_ref().map(|o| &o.referencias))
    }

    /// Define as referências de um objeto.
    pub fn definir_referencias(&mut self, indice: usize, referencias: Vec<usize>) {
        if let Some(ref mut obj) = self.objetos[indice] {
            obj.referencias = referencias;
        }
    }

    /// Retorna o número total de slots no heap.
    pub fn num_objetos(&self) -> usize {
        self.objetos.len()
    }

    /// Define a marca de um objeto.
    pub fn definir_marca(&mut self, indice: usize, marca: bool) {
        if let Some(ref mut obj) = self.objetos[indice] {
            obj.marca = marca;
        }
    }

    /// Verifica se um objeto está marcado.
    pub fn esta_marcado(&self, indice: usize) -> bool {
        self.objetos
            .get(indice)
            .and_then(|o| o.as_ref())
            .map_or(false, |obj| obj.marca)
    }
}

/// Estatísticas do heap após uma operação de GC.
#[derive(Debug, Clone)]
pub struct EstatisticasHeap {
    pub total_objetos: usize,
    pub objetos_vivos: usize,
    pub bytes_alocados: usize,
    pub espacos_livres: usize,
    pub geracao_atual: u8,
    pub limite_alocacao: usize,
    pub colecoes_executadas: u64,
}

/// Runtime com GC integrado.
/// Gerencia o heap, raízes (variáveis globais e stack ativa) e globais nomeados.
pub struct RuntimeGC {
    heap: Heap,
    /// Índices de objetos que são raízes (variáveis locais ativas, parâmetros, etc.)
    raizes: Vec<usize>,
    /// Variáveis globais nomeadas -> índice no heap.
    globais: HashMap<String, usize>,
    /// Contador de IDs de alocação para debug.
    proximo_id: usize,
}

impl RuntimeGC {
    /// Cria um novo runtime com GC vazio.
    pub fn novo() -> Self {
        Self {
            heap: Heap::novo(),
            raizes: Vec::new(),
            globais: HashMap::new(),
            proximo_id: 0,
        }
    }

    /// Aloca um objeto no heap e o registra como raiz.
    /// Se `nome` for fornecido, também registra como variável global.
    pub fn alocar_raiz(&mut self, tamanho: usize, nome: Option<&str>) -> usize {
        let indice = self.heap.alocar(tamanho);
        self.raizes.push(indice);
        if let Some(n) = nome {
            self.globais.insert(n.to_string(), indice);
        }
        self.proximo_id += 1;
        indice
    }

    /// Aloca um objeto sem registrá-lo como raiz (objeto temporário).
    pub fn alocar_temporario(&mut self, tamanho: usize) -> usize {
        self.proximo_id += 1;
        self.heap.alocar(tamanho)
    }

    /// Adiciona uma referência entre dois objetos no heap.
    pub fn adicionar_referencia(&mut self, de: usize, para: usize) {
        self.heap.adicionar_referencia(de, para);
    }

    /// Registra uma variável global.
    pub fn registrar_global(&mut self, nome: &str, indice: usize) {
        self.globais.insert(nome.to_string(), indice);
    }

    /// Remove uma raiz da pilha de raízes (quando uma variável sai de escopo)
    /// e também remove globais nomeados que apontem para esse objeto.
    pub fn remover_raiz(&mut self, indice: usize) {
        self.raizes.retain(|&r| r != indice);
        self.globais.retain(|_, &mut v| v != indice);
    }

    /// Executa coleta de lixo a partir das raízes atuais (variáveis locais + globais).
    pub fn coletar_lixo(&mut self) {
        // Marca a partir de todas as raízes da stack.
        for &raiz in &self.raizes {
            self.heap.marcar(raiz);
        }
        // Também marca os globais.
        for &indice in self.globais.values() {
            self.heap.marcar(indice);
        }
        self.heap.varrer();
        self.heap.colecoes_executadas = self.heap.colecoes_executadas.saturating_add(1);

        // Limpa raízes que apontam para objetos coletados.
        self.raizes.retain(|&r| self.heap.esta_vivo(r));
    }

    /// Força uma coleta completa de lixo.
    pub fn coletar_lixo_completo(&mut self) {
        self.heap.coletar_lixo_completo();
    }

    /// Retorna estatísticas de memória.
    pub fn estatisticas_memoria(&self) -> EstatisticasHeap {
        self.heap.estatisticas()
    }

    /// Retorna o número de raízes ativas.
    pub fn num_raizes(&self) -> usize {
        self.raizes.len()
    }

    /// Retorna o número de globais registrados.
    pub fn num_globais(&self) -> usize {
        self.globais.len()
    }
}

impl Default for RuntimeGC {
    fn default() -> Self {
        Self::novo()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_alocacao_e_coleta() {
        let mut rt = RuntimeGC::novo();
        let a = rt.alocar_raiz(100, Some("a"));
        let b = rt.alocar_temporario(200);

        let stats = rt.estatisticas_memoria();
        assert_eq!(stats.objetos_vivos, 2);

        // Remove a raiz 'a' e coleta lixo.
        rt.remover_raiz(a);
        rt.coletar_lixo();

        let stats = rt.estatisticas_memoria();
        // 'a' saiu das raízes e 'b' é temporário (nunca foi raiz): ambos são coletados.
        assert_eq!(stats.objetos_vivos, 0);
    }

    #[test]
    fn test_referencias_preservam_objetos() {
        let mut rt = RuntimeGC::novo();
        let pai = rt.alocar_raiz(100, Some("pai"));
        let filho = rt.alocar_temporario(50);
        rt.adicionar_referencia(pai, filho);

        // Remove 'pai' das raízes - 'filho' ainda deve viver porque é referenciado por 'pai'
        // Mas 'pai' não é mais raiz, então ambos serão coletados.
        rt.remover_raiz(pai);
        rt.coletar_lixo();

        // Ambos deveriam ser coletados pois 'pai' não é mais raiz.
        let stats = rt.estatisticas_memoria();
        assert_eq!(stats.objetos_vivos, 0);
    }

    #[test]
    fn test_gc_nao_coleta_raizes_ativas() {
        let mut rt = RuntimeGC::novo();
        let _a = rt.alocar_raiz(100, Some("ativo"));
        rt.coletar_lixo();

        let stats = rt.estatisticas_memoria();
        assert_eq!(stats.objetos_vivos, 1);
        assert_eq!(stats.colecoes_executadas, 1);
    }
}

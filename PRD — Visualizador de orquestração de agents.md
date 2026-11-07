# PRD — Visualizador de orquestração de agents

Nov 6, 2026 · @Pedro

## Resumo e problema

**Orquestra** (codinome) é um app desktop (Tauri + Rust + React) em que um agent líder divide uma tarefa de programação e delega as partes para agents workers (Claude Code, Codex e outros CLIs). Enquanto isso, a interface mostra ao vivo, num grafo e num quadro, quem está fazendo o quê, quanto custa e o que mudou no código.

A inspiração é o quadro de orquestração do [Alethe](https://github.com/Kc1t/alethe-agents). A diferença: no Alethe esse quadro é um recurso opcional dentro de um workspace de terminais; aqui a orquestração visual é o produto.

**O problema.** Rodar vários agents em paralelo hoje significa várias janelas de terminal e muita coordenação manual:

- **Coordenar**: dividir a tarefa, escrever um brief para cada agent e juntar os resultados é trabalho humano.
- **Enxergar**: não há visão do todo; para saber quem travou ou terminou, é preciso olhar terminal por terminal.
- **Controlar custo**: tokens e gastos ficam espalhados em cada CLI; nada impede usar o modelo mais caro numa tarefa trivial.
- **Evitar conflitos**: dois agents editando o mesmo repositório pisam um no outro.
- **Aprender**: os padrões de orquestração (orquestrador-workers, fan-out paralelo, avaliador-otimizador) ficam abstratos sem vê-los acontecer.

## Objetivos, não-objetivos e métricas

O sucesso da v1 é descrever uma tarefa, ver o líder dividi-la em subtarefas, assistir os workers rodando em paralelo em worktrees isoladas e aceitar os diffs dentro do app.

**Objetivos**

1. Orquestração líder → workers usando CLIs reais, começando por Claude Code e Codex, cada worker na sua própria git worktree.
2. Visualização ao vivo: grafo de delegação, quadro de cards e timeline, com status, tokens, custo e diff por worker.
3. Agnóstico de provider: cada CLI entra por um adaptador que lança o processo e traduz a saída JSON para eventos canônicos.
4. Humano no controle: aprovar o plano, pausar, cancelar, reatribuir e aceitar ou rejeitar cada diff.
5. Local-first, num app desktop leve.

**Não-objetivos (v1)**

- Gerenciador completo de terminais, projetos e layouts (o foco do Alethe).
- Editor de código ou IDE.
- Gestão de MCP servers e skills dos CLIs.
- Sync em nuvem, contas ou uso multiusuário.
- Observar sessões que rodam fora do app (fica para a fase 4).

**Métricas de sucesso**

| Métrica | Meta v1 |
| --- | --- |
| Tempo da instalação até a primeira orquestração | < 10 min |
| Latência evento do worker → tela | < 300 ms |
| Workers simultâneos sem travar a UI | ≥ 8 |
| Memória do app ocioso | < 150 MB |
| Providers como worker | Claude Code + Codex |
| Uso próprio | 10 tarefas reais orquestradas, ≥ 50% dos diffs aceitos |

## Público-alvo e casos de uso

O usuário primário é o próprio autor: um desenvolvedor aprendendo a construir agents, que já usa Claude Code no dia a dia.

| Persona | Contexto | O que precisa |
| --- | --- | --- |
| Dev aprendendo agents | Usa Claude Code e quer entender multi-agente na prática | Ver a orquestração acontecendo e mexer nela |
| Dev com vários CLIs | Tem Claude Code e Codex instalados, com as próprias contas | Usar os dois juntos numa tarefa, sem alternar terminais |
| Dev preocupado com custo | Paga por uso ou tem cotas limitadas | Modelo caro só para planejar e revisar; execução em workers baratos |

**Casos de uso principais**

1. *"Implementa a feature X"*: o líder propõe 4 subtarefas, o usuário aprova, os workers rodam em paralelo e o grafo acende conforme cada um avança.
2. *"Barato primeiro"*: um playbook manda tarefas simples (testes, docs) para um worker mais barato e reserva o modelo caro para o plano e a revisão.
3. *"Algo travou"*: um card fica vermelho; o usuário abre o stream do worker, cancela e reatribui a subtarefa para outro provider.
4. *"Revisar o resultado"*: diffs por worker lado a lado, com aceitar (merge da worktree) ou pedir ajuste.
5. *"Entender um padrão"*: rodar um playbook avaliador-otimizador e assistir o replay passo a passo.

## Requisitos funcionais

O líder decide e o app executa: o líder nunca lança processos sozinho, ele pede ao app por meio de ferramentas MCP, e é isso que torna cada passo visível e controlável.

### Como o líder funciona

O líder é um agent CLI (Claude Code por padrão) que roda dentro do app com um servidor MCP local do Orquestra conectado. Esse servidor oferece ferramentas como `plan_tasks`, `dispatch_worker`, `get_worker_status`, `read_result` e `cancel_worker`. O líder recebe o objetivo e o playbook, propõe o plano, despacha os workers e lê apenas os resultados finais deles, não os transcripts inteiros.

### Como os workers rodam

Cada worker é um CLI em modo não interativo, lançado pelo app numa git worktree própria, com o brief da subtarefa como prompt. O adaptador lê a saída em JSON linha a linha e a converte em eventos canônicos. Ao terminar, o worker entrega `result.md` e o diff da worktree.

| Provider | Como o app lança | O que o adaptador lê | Fase |
| --- | --- | --- | --- |
| Claude Code | `claude -p "<brief>" --output-format stream-json --verbose` | Mensagens em stream (init, assistant, ferramentas) e o resultado final com `session_id` e custo ([docs](https://docs.claude.com/en/docs/claude-code/headless)) | 1 |
| Codex | `codex exec --json "<brief>"` (edição liberada com `--full-auto`) | Eventos `thread.*`, `turn.*` (uso de tokens no `turn.completed`) e `item.*`: comandos, arquivos alterados, chamadas MCP ([docs](https://developers.openai.com/codex/noninteractive.md)) | 2 |
| Outros CLIs | Adaptador via plugin | Conforme cada CLI | 4 |

### Lista priorizada

| ID | Requisito | Prioridade | Fase |
| --- | --- | --- | --- |
| O1 | Criar orquestração: objetivo, repositório e playbook | P0 | 1 |
| O2 | Subtarefas escritas à mão, despachadas para workers (sem líder) | P0 | 1 |
| O3 | Workers em git worktrees isoladas, em paralelo, com limite de concorrência | P0 | 1 |
| O4 | Quadro de cards por worker: status, provider, modelo, tempo, tokens, custo, último passo | P0 | 1 |
| O5 | Painel do worker: stream de eventos (mensagens, comandos, arquivos alterados) | P0 | 1 |
| O6 | Líder via MCP: gera o plano (subtarefas, provider, dependências) para o usuário aprovar ou editar | P0 | 2 |
| O7 | Grafo ao vivo líder → workers, com dependências e status por cor | P0 | 2 |
| O8 | Revisão de diff por worker: aceitar (merge), rejeitar ou pedir ajuste | P0 | 3 |
| O9 | Controles: pausar, cancelar, reatribuir a outro provider, reexecutar com brief editado | P1 | 3 |
| O10 | Orçamento por orquestração com parada automática | P1 | 3 |
| O11 | Timeline (Gantt) com paralelismo e caminho crítico | P1 | 3 |
| O12 | Playbooks salvos em YAML: regras por tipo de tarefa, custo e cota | P1 | 3 |
| O13 | Detecção de conflito entre worktrees antes do merge | P2 | 3 |
| O14 | Histórico e replay de orquestrações passadas | P1 | 4 |
| O15 | Importar sessões do Claude Code feitas fora do app (transcripts JSONL) | P2 | 4 |

## Requisitos não funcionais

Workers têm permissão para editar código e rodar comandos, então segurança e isolamento pesam tanto quanto performance.

- **Segurança e isolamento.** Todo worker roda numa git worktree própria, nunca no branch do usuário. Flags que pulam aprovações (`--dangerously-skip-permissions` no Claude Code, `--full-auto` no Codex) só com opt-in explícito por orquestração. As *capabilities* do Tauri restringem quais comandos do Rust o frontend pode chamar.
- **Performance.** O núcleo em Rust (tokio) lê os streams de até 8 processos em paralelo sem bloquear; eventos vão para a UI em lotes (\~16 ms). Grafo e timeline renderizam em Canvas quando houver muitos nós.
- **Leveza.** Tauri usa o WebView do sistema: instalador pequeno e meta de < 150 MB de memória com o app ocioso.
- **Local-first e privacidade.** O app não envia nada a servidores próprios; os únicos dados que saem são os que cada CLI já envia ao seu provider. Credenciais ficam nos próprios CLIs; o app não guarda chaves de API. Sem telemetria por padrão.
- **Robustez.** Worker que morre vira card em erro com o `stderr` visível. Se o app reiniciar, o estado volta do SQLite e cada worker é retomado (quando o CLI suporta `--resume`) ou marcado como interrompido.
- **Extensibilidade.** Um novo CLI = implementar o trait `AgentAdapter` (lançar, converter cada linha em evento, cancelar), sem tocar no orquestrador nem na UI.
- **Multiplataforma.** macOS, Linux e Windows, com atenção a caminhos longos e worktrees no Windows.

## Arquitetura técnica

Um app Tauri: o núcleo em Rust lança e acompanha os processos dos agents, guarda o estado em SQLite e envia eventos para a interface React.

&#91;embedded content: arquitetura · frontend React, núcleo Rust, líder e workers\]

O orquestrador é a peça central: tanto o líder (via MCP) quanto o usuário (via UI) passam por ele, então toda ação fica registrada e aparece no grafo.

### Fluxo de uma orquestração

1. O usuário descreve o objetivo, escolhe o repositório e o playbook.
2. O app inicia o líder (Claude Code) com o servidor MCP do Orquestra configurado.
3. O líder chama `plan_tasks`; a UI mostra o plano para aprovação ou edição.
4. Para cada subtarefa aprovada, o líder chama `dispatch_worker`; o orquestrador cria a worktree e o adaptador lança o CLI.
5. Cada linha JSON do worker vira um evento canônico, gravado no SQLite e enviado à UI.
6. O worker termina com `result.md` e um diff; o líder lê o resultado com `read_result` e decide o próximo passo.
7. O usuário revisa os diffs e aceita (merge da worktree) ou pede ajuste.

### Modelo de dados

```rust
struct Orchestration { id: Uuid, repo_path: PathBuf, goal: String, playbook: String,
                       status: Status, budget_usd: Option<f64>, created_at: DateTime<Utc> }

struct Task { id: Uuid, orchestration_id: Uuid, title: String, brief: String,
              depends_on: Vec<Uuid>, status: Status }

struct Worker { id: Uuid, task_id: Uuid, provider: Provider, model: Option<String>,
                worktree: PathBuf, pid: Option<u32>, session_id: Option<String>,
                tokens_in: u64, tokens_out: u64, cost_usd: f64, status: Status }

enum EventKind { Started, Message, ToolCall, Command, FileChanged, Usage, Result, Error, Finished }

struct Event { seq: u64, worker_id: Uuid, ts: DateTime<Utc>, kind: EventKind,
               payload: serde_json::Value }   // linha original preservada
```

### Ferramentas MCP do líder

| Ferramenta | O que faz |
| --- | --- |
| `plan_tasks` | Registra o plano (subtarefas, provider sugerido, dependências) e espera aprovação na UI |
| `dispatch_worker` | Cria a worktree e lança um worker com o brief |
| `get_worker_status` | Status, tempo, tokens e custo de um ou mais workers |
| `read_result` | Devolve `result.md` e o resumo do diff de um worker |
| `cancel_worker` | Encerra um worker e marca a subtarefa |

### Stack

- **Núcleo (Rust):** Tauri 2; `tokio::process` para os processos dos agents; `serde_json` para ler o stream; SQLite com `rusqlite` ou `sqlx`; git via CLI ou `git2` para worktrees, diffs e merge; `rmcp` (SDK de MCP em Rust) para o servidor do líder.
- **Ponte:** *commands* do Tauri para ações da UI; *events*/*channels* do Tauri para o stream de eventos.
- **Frontend (React):** TypeScript + Vite; React Flow para o grafo; xterm.js para ver a saída bruta de um worker; um visualizador de diff (Monaco ou `react-diff-view`); TanStack Query e Zustand para estado.

### Estrutura do repositório

```text
orquestra/
  src-tauri/src/
    orchestrator/   # estado, fila, orçamento
    adapters/       # claude_code.rs, codex.rs
    mcp/            # servidor MCP do líder
    git/            # worktrees, diffs, merge
    store/          # SQLite + migrações
  src/              # React: graph/, board/, timeline/, review/
  playbooks/        # YAML
  examples/         # tarefas de exemplo por padrão de orquestração
```

## Roadmap

Quatro fases, cada uma utilizável sozinha: primeiro os workers com subtarefas escritas à mão, depois o líder automático, depois o controle fino.

&#91;embedded content: roadmap · 4 fases, 3 gates\]

Começar sem líder é proposital: a fase 1 obriga a resolver o mais difícil (lançar CLIs, ler o stream, isolar worktrees, mostrar tudo ao vivo), e o líder da fase 2 vira só mais um cliente do orquestrador. Junto de cada fase, vale montar uma tarefa de exemplo em `examples/` para o padrão de orquestração correspondente. As datas ficam em aberto, no ritmo de um projeto pessoal.

## Riscos e questões em aberto

O maior risco técnico é depender da saída JSON dos CLIs, que muda entre versões; o maior risco prático é workers com permissão de escrita gastando ou quebrando coisas sem supervisão.

| Risco | Impacto | Mitigação |
| --- | --- | --- |
| Formato do stream dos CLIs muda (o do Codex não traz versão de schema) | Adaptador quebra após uma atualização | Adaptadores com testes sobre saídas gravadas; linha original preservada no evento; campos desconhecidos ignorados sem erro |
| Workers editando os mesmos arquivos | Conflitos no merge | Uma worktree por worker; dependências no plano; detecção de conflito antes do merge |
| Custo descontrolado | Conta alta ou cota estourada | Orçamento por orquestração, limite de concorrência, parada automática |
| Flags que pulam aprovação | Comando destrutivo sem revisão | Só dentro de worktree, com opt-in por orquestração; sandbox do Codex como padrão |
| Licença do Alethe (AGPL-3.0) | Copiar código obriga o projeto a ser AGPL | Usar o Alethe só como referência de ideias; código escrito do zero |
| Curva de aprendizado de Rust + escopo grande | Projeto não termina | Fase 1 pequena e útil sozinha; lógica pesada isolada em módulos simples |

**Questões em aberto**

- [ ] O líder deve ser um CLI (Claude Code + MCP) ou uma chamada direta à API do modelo?
- [ ] Mostrar o terminal real (PTY) de cada worker, ou só o stream de eventos?
- [ ] Merge sempre manual, ou automático quando os testes passam?
- [ ] Playbooks em YAML editado à mão, ou com editor visual de fluxo?
- [ ] Nome definitivo e licença (MIT?).

**Referências**

- [Alethe — README](https://github.com/Kc1t/alethe-agents)
- [Claude Code — modo headless](https://docs.claude.com/en/docs/claude-code/headless)
- [Codex — modo não interativo](https://developers.openai.com/codex/noninteractive.md)
- [Claude Code — hooks reference](https://code.claude.com/docs/en/hooks)

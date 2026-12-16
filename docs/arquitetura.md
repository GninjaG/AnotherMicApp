# Arquitetura do AMA

O executável e a biblioteca de áudio continuam no pacote Rust `micclean`.
O executável monta os componentes em `src/main.rs`. A interface usa Slint
com Winit e FemtoVG sobre OpenGL. O backend de controle roda na thread principal para preservar o ciclo de
vida dos editores VST.

| Para alterar | Comece por |
| --- | --- |
| Layout e painéis | `ui/main.slint` e `ui/monitor.slint` |
| Aparência e animações | `ui/controls.slint` e `ui/main.slint` |
| Campos e controles reutilizáveis | `ui/controls.slint` e `src/app/fields.rs` |
| Controles dos efeitos | `src/app/cards.rs` e `src/app/edits.rs` |
| Curvas, FFT e níveis | `src/app/graph.rs` e `src/app/meters.rs` |
| Janelas e ajustes | `src/app/dialogs.rs` e `src/app/settings.rs` |
| Bandeja, atalhos e fechamento | `src/app/desktop.rs` e `src/app/sys.rs` |
| Seleção e importação de presets | `src/app/preset_actions.rs` |
| Persistência e migração | `src/backend/presets.rs` e `src/backend/storage.rs` |
| Comandos, plugins e reconstrução da cadeia | `src/backend/mod.rs` |
| Dispositivos e processamento em tempo real | `src/engine.rs`, `src/audio.rs`, `src/dsp.rs` e `src/fx/` |

## Interface

O arquivo `build.rs` compila `ui/main.slint` e os componentes que ele importa.
O arquivo `src/app/mod.rs` conecta os callbacks e os modelos do Slint ao
controlador Rust. O tema fica em `Theme`. Os dados do painel direito chegam
por `Monitor`. Cada bloco recebe um identificador estável, independente de
sua posição na lista. A leitura de níveis usa um modelo separado, para
evitar recriar os controles de edição a cada atualização.

## Fluxo de uma edição

1. O controle chama `Theme.act` ou `Monitor.point`. Em `src/app/edits.rs`,
   `AmaApp` localiza o bloco pelo identificador e aplica os parâmetros no
   preset em memória. A seleção e os cartões abertos ficam em `AmaApp`.
2. O backend converte a edição em comandos `Cmd`. Mudanças de ganho e
   coeficientes seguem imediatamente. Reconstruções de um mesmo bloco são
   agrupadas por 50 ms. A troca de cadeia limpa as edições pendentes.
3. O motor consome os comandos entre quadros de 480 amostras a 48 kHz.
   A construção dos efeitos e a liberação de plugins ficam fora do
   processamento de cada quadro.
4. A interface lê métricas atômicas e solicita o espectro quando visível.
   A fila em `src/engine/spectrum.rs` descarta quadros de visualização
   quando cheia. Somente o consumidor usa o mutex. A FFT roda na interface.
   A curva de ganho é recalculada quando a cadeia, a seleção, o volume ou a
   largura mudam. Os caminhos vetoriais são desenhados em `ui/monitor.slint`.

## Verificação

Na pasta `micclean`, use `cargo test --locked --release` para testar e
`cargo build --locked --release --bin AMA` para gerar o executável.
Para medir em condições comparáveis, espere a compilação terminar e rode
`cargo run --locked --release --bin mcbench` com o computador ocioso.
Compare média, p99 e máximo. O benchmark usa gravações de teste e não
inclui a janela, o agendamento do WASAPI ou os VSTs do usuário.

Ao testar com dispositivos reais, mantenha o mesmo preset, tamanhos de
buffer e dispositivos. Compare períodos iguais com a janela aberta, com o
espectro desativado e com o programa na bandeja. Confira os incrementos
de `out_underrun` e `ref_underrun` separadamente em `ama.log`.

## Medições locais da migração em 15/12/2026

O ponto de comparação foi a versão modularizada com egui. Os dois testes
abaixo foram executados separadamente, sem compilação concorrente.

### Motor de áudio

O `mcbench` em release processou as mesmas gravações em três execuções por
versão, na ordem nova, anterior, anterior, nova, nova, anterior. Cada coluna
mostra o tempo de processamento de um quadro de 10 ms. A última coluna usa
o maior valor observado nas três execuções.

| Versão | Mediana das médias | Mediana dos p99 | Máximo |
| --- | ---: | ---: | ---: |
| Anterior | 1,239 ms | 1,638 ms | 2,728 ms |
| Nova | 1,231 ms | 1,664 ms | 2,701 ms |

As pequenas diferenças variam entre execuções. Este teste isolado não mede
falhas de buffer com o microfone, o cabo virtual e os plugins em uso.

### Interface com sinal simulado

Dois executáveis temporários com as interfaces reais e um motor simulado
atualizaram os medidores e o espectro com uma senoide de frequência e
amplitude variáveis em uma janela de 1280 × 800. Ambos foram compilados com
`opt-level=3` e ThinLTO. A ordem foi egui, Slint, Slint, egui, com dois
testes experimentais de sincronização vertical entre as rodadas. Cada
processo durou 14 segundos. Após 3 segundos de aquecimento, medimos o
tempo de CPU por 8 segundos e lemos a memória privada ao final da amostra.

| Interface | CPU do processo por segundo | Memória privada | Leituras de espectro em 14 s |
| --- | ---: | ---: | ---: |
| egui | 50,68 e 52,70 ms | 141,71 e 142,07 MiB | 414 e 416 |
| Slint | 91,72 e 97,56 ms | 155,57 e 155,77 MiB | 409 e 409 |

O painel animado em Slint teve custo maior de CPU e memória. As leituras
contam solicitações de sinal, sem medir os quadros apresentados pela GPU.
Os valores excluem processamento real de áudio e não estimam o consumo
do aplicativo na bandeja. O executável passou de 73.107.968 para 79.444.480 bytes.

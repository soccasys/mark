---
title: Mermaid Diagrams Showcase
subtitle: Flowcharts, State Machines, Sequence, Class, ER & Charts
author: Mark
paper: a4
margin: 2.2cm
font_size: 10.5pt
---

# Mermaid Diagrams Showcase

This document exercises Mark's pure-Rust Mermaid rendering pipeline across flowcharts, state machines, sequence diagrams, UML class diagrams, entity-relationship diagrams, and charts.

Click any diagram to edit its source live, toggle Dark mode (`Ctrl+Shift+D`), or export to vector PDF (`Ctrl+Shift+E`).

---

## Flowchart with Subgraphs

```mermaid
flowchart TD
    subgraph Client
        UI[Editor Canvas] --> Cache[Render Cache]
    end
    subgraph Engine
        Parser[Markdown Parser] --> Math[MiTeX + Typst]
        Parser --> Diagram[Mermaid SVG]
    end
    UI -->|Edit| Parser
    Math --> Cache
    Diagram --> Cache
    Cache -->|Paint| UI
```

## State Machine — Bidirectional Transitions

```mermaid
stateDiagram-v2
    [*] --> Clean
    Clean --> Dirty: Edit
    Dirty --> Clean: Save / Undo
```

## State Machine — Composite State, Self-Loop & Note

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Active: start

    state Active {
        [*] --> Running
        Running --> Paused: pause
        Paused --> Running: resume
        Running --> Running: tick
    }

    Active --> Error: fault
    Error --> Idle: reset
    Active --> Done: finish
    Done --> [*]
    note right of Active
        Handles work loop
    end note
```

## State Machine — Choice, Fork & Join

```mermaid
stateDiagram-v2
    state if_state <<choice>>
    state fork_state <<fork>>
    state join_state <<join>>

    [*] --> Validating
    Validating --> if_state
    if_state --> Rejected: invalid
    if_state --> fork_state: valid
    fork_state --> TaskA
    fork_state --> TaskB
    TaskA --> join_state
    TaskB --> join_state
    join_state --> Completed
    Rejected --> [*]
    Completed --> [*]
```

## State Machine — TCP Connection Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Closed
    Closed --> Listen: passive open
    Closed --> SynSent: active open / SYN
    Listen --> SynReceived: SYN / SYN+ACK
    SynSent --> SynReceived: SYN / SYN+ACK
    SynSent --> Established: SYN+ACK / ACK
    SynReceived --> Established: ACK
    Established --> FinWait1: close / FIN
    Established --> CloseWait: FIN / ACK
    FinWait1 --> FinWait2: ACK
    FinWait1 --> Closing: FIN / ACK
    FinWait2 --> TimeWait: FIN / ACK
    Closing --> TimeWait: ACK
    TimeWait --> Closed: timeout
    CloseWait --> LastAck: close / FIN
    LastAck --> Closed: ACK
    Closed --> [*]
```

## Sequence Diagram

```mermaid
sequenceDiagram
    participant U as User
    participant E as Editor
    participant M as Mermaid
    U->>E: Type diagram
    activate E
    E->>M: render_svg(source)
    alt Valid syntax
        M-->>E: SVG string
        E-->>U: Render bitmap
    else Syntax error
        M-->>E: DiagramDiagnostic
        E-->>U: Red error card
    end
    deactivate E
```

## Class & Entity-Relationship Diagrams

```mermaid
classDiagram
    class TabManager {
        +new_tab()
        +open_file()
        +close_tab()
    }
    class DocumentTab {
        +buffer: DocumentBuffer
        +selection: Selection
        +is_dirty() bool
    }
    TabManager "1" --> "*" DocumentTab
```

```mermaid
erDiagram
    CUSTOMER ||--o{ ORDER : places
    ORDER ||--|{ LINE_ITEM : contains
    PRODUCT ||--o{ LINE_ITEM : includes
```

## Charts & Mindmap

```mermaid
pie title Editor Stack
    "Rust" : 70
    "GPUI" : 20
    "Typst" : 10
```

```mermaid
mindmap
    root((Mark))
        Editor
            Rope Buffer
            Undo History
        Rendering
            LaTeX Math
            Mermaid SVG
```

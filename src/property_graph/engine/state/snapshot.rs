//! Bulk load of a graph snapshot (Speed P2b).
//!
//! A checkpoint image stores each graph as its canonical body stream
//! (`property_graph::frame::compacted_bodies`). Loading it builds the graph
//! directly — nodes and edges are inserted in ID order, adjacency lists are
//! sorted once, declared rules are checked once per graph — instead of
//! applying every entry with per-entry undo, adjacency insertion and schema
//! checks. The result equals replaying the same bodies with
//! [`GraphState::apply_at`]; anything a canonical writer cannot produce is
//! rejected. Gap 4: a temporal edge's `PutEdge` also restates its revision,
//! which only a snapshot accepts, so the edge keeps it. A file with
//! `FLAG_GRAPH_REVISIONS` restates every other node or edge revision below
//! the snapshot sequence with a `NodeRevision`/`EdgeRevision` entry directly
//! after it, so offline compaction keeps revisions exact.

use super::super::codec::TemporalEntry;
use super::*;

/// How far the stream of the graph being loaded has progressed; entries
/// must not go back to an earlier phase.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Created,
    Schema,
    Nodes,
    Edges,
    Attachments,
}

const NON_CANONICAL: GraphError = GraphError::Corrupt("non-canonical graph snapshot");

/// [`GraphState::from_snapshot`] one body at a time (P3a): each body
/// pushed moves its entries into the state being built, so a reader of a
/// snapshot spread over many frames holds the state built so far and the
/// body it decoded, never every decoded body beside the state built from
/// them. Pushing the bodies and finishing accepts and refuses exactly what
/// loading them at once does. After an error the builder must be dropped.
pub struct SnapshotBuilder {
    state: GraphState,
    /// The graph whose stream has not reached its `GraphHighWater` yet.
    open: Option<(Graph, Phase)>,
    sequence: u64,
}

impl SnapshotBuilder {
    /// An empty snapshot restated at `sequence`.
    pub fn new(sequence: u64) -> Self {
        Self {
            state: GraphState::new(),
            open: None,
            sequence,
        }
    }

    /// Loads the next body of the snapshot.
    pub fn push(&mut self, body: GraphBody) -> Result<(), GraphError> {
        body.validate()?;
        let (state, sequence) = (&mut self.state, self.sequence);
        state.last_sequence = sequence;
        let graph_id = body.graph_id;
        for entry in body.entries {
            match self.open.as_mut() {
                None => {
                    self.open = Some((state.created(graph_id, sequence, entry)?, Phase::Created))
                }
                Some((graph, phase)) => {
                    if graph.id != graph_id {
                        return Err(NON_CANONICAL);
                    }
                    if let GraphEntry::GraphHighWater {
                        next_node_id,
                        next_edge_id,
                    } = entry
                    {
                        let (graph, _) = self.open.take().expect("graph is open");
                        state.close(graph, next_node_id, next_edge_id)?;
                    } else {
                        *phase = state.load_entry(graph, *phase, sequence, entry)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The loaded state, once every graph closed with its high-water.
    pub fn finish(self) -> Result<GraphState, GraphError> {
        if self.open.is_some() {
            return Err(NON_CANONICAL);
        }
        Ok(self.state)
    }
}

impl GraphState {
    /// Builds the state described by canonical snapshot bodies restated at
    /// `sequence`: per graph in ascending ID order, `CreateGraph`, an
    /// optional `PutSchema`, nodes and then edges in strictly ascending ID
    /// order, attachments in ascending (node, collection) order and a
    /// closing `GraphHighWater`. One graph may span several bodies.
    pub fn from_snapshot(
        sequence: u64,
        bodies: impl IntoIterator<Item = GraphBody>,
    ) -> Result<Self, GraphError> {
        let mut builder = SnapshotBuilder::new(sequence);
        for body in bodies {
            builder.push(body)?;
        }
        builder.finish()
    }

    /// Restores the original revisions of graph `graph`'s nodes and edges,
    /// which its snapshot bodies loaded at the image sequence (P3a kind 5).
    /// The (ID, revision) pairs list exactly its nodes and then its edges
    /// in ascending ID order. A temporal edge keeps the revision its own
    /// entry restated, which must equal its pair's (Gap 4).
    pub fn restore_revisions(
        &mut self,
        graph: GraphId,
        nodes: &[(u64, u64)],
        edges: &[(u64, u64)],
    ) -> Result<(), GraphError> {
        const MISMATCH: GraphError = GraphError::Corrupt("graph revisions do not match");
        let graph = self.graphs.get_mut(&graph).ok_or(MISMATCH)?;
        if graph.nodes.len() != nodes.len() || graph.edges.len() != edges.len() {
            return Err(MISMATCH);
        }
        for (node, &(id, revision)) in graph.nodes.values_mut().zip(nodes) {
            if node.id != NodeId(id) {
                return Err(MISMATCH);
            }
            node.revision = revision;
        }
        for (edge, &(id, revision)) in graph.edges.values_mut().zip(edges) {
            if edge.id != EdgeId(id) {
                return Err(MISMATCH);
            }
            // Gap 4: a temporal edge's own snapshot entry restated its
            // revision, which the supplement must match (the image check
            // compares them alike).
            if graph.segments.contains_key(&edge.id) {
                if edge.revision != revision {
                    return Err(MISMATCH);
                }
                continue;
            }
            edge.revision = revision;
        }
        Ok(())
    }

    fn created(
        &self,
        graph_id: GraphId,
        sequence: u64,
        entry: GraphEntry,
    ) -> Result<Graph, GraphError> {
        let GraphEntry::CreateGraph { name } = entry else {
            return Err(NON_CANONICAL);
        };
        if self
            .graphs
            .last_key_value()
            .is_some_and(|(last, _)| *last >= graph_id)
        {
            return Err(GraphError::GraphIdUnavailable(graph_id));
        }
        if self.names.contains_key(&name) {
            return Err(GraphError::GraphNameExists(name));
        }
        Ok(Graph::new(graph_id, name, sequence))
    }

    /// Adds one entry of an open graph and returns the phase it belongs to.
    fn load_entry(
        &mut self,
        graph: &mut Graph,
        phase: Phase,
        sequence: u64,
        entry: GraphEntry,
    ) -> Result<Phase, GraphError> {
        match entry {
            GraphEntry::PutSchema { schema } if phase == Phase::Created => {
                graph.schema = schema;
                Ok(Phase::Schema)
            }
            GraphEntry::PutNode {
                node_id,
                key,
                labels,
                properties,
            } if phase <= Phase::Nodes => {
                if graph
                    .nodes
                    .last_key_value()
                    .is_some_and(|(last, _)| *last >= node_id)
                {
                    return Err(GraphError::NodeIdUnavailable(node_id));
                }
                if graph.node_keys.contains_key(&key) {
                    return Err(GraphError::NodeKeyExists(key));
                }
                new_id(&mut graph.next_node_id, node_id.0)?;
                graph.insert_node(GraphNode {
                    id: node_id,
                    key,
                    labels,
                    properties,
                    revision: sequence,
                });
                Ok(Phase::Nodes)
            }
            GraphEntry::PutEdge {
                edge_id,
                source,
                destination,
                relationship,
                key,
                properties,
            } if phase <= Phase::Edges => {
                graph.load_edge(GraphEdge {
                    id: edge_id,
                    key,
                    source,
                    relationship,
                    destination,
                    properties,
                    revision: sequence,
                })?;
                Ok(Phase::Edges)
            }
            // Gap 4: a temporal edge restated with its whole series and its
            // revision; it needs the capability, which a snapshot that has
            // one implies in a build that supports it.
            GraphEntry::Temporal(TemporalEntry::PutEdge {
                edge_id,
                revision,
                source,
                destination,
                relationship,
                key,
                segments,
            }) if phase <= Phase::Edges => {
                if !super::super::temporal::supported() {
                    return Err(GraphError::InvalidTemporal(
                        super::super::temporal::reason::CAPABILITY,
                    ));
                }
                if !super::super::codec::revision_fits(revision, Some(sequence)) {
                    return Err(NON_CANONICAL);
                }
                super::super::temporal::validate_series(&segments)?;
                super::super::codec::check_series_bytes(&relationship, key.as_deref(), &segments)?;
                graph.load_edge(GraphEdge {
                    id: edge_id,
                    key,
                    source,
                    relationship,
                    destination,
                    properties: Properties::new(),
                    revision,
                })?;
                graph.segments.insert(edge_id, segments);
                self.temporal = true;
                Ok(Phase::Edges)
            }
            // A restated revision below the snapshot sequence directly
            // follows its node or edge, before any deadline.
            GraphEntry::NodeRevision { node_id, revision }
                if phase == Phase::Nodes
                    && revision < sequence
                    && graph.node_expiry.get(node_id).is_none() =>
            {
                let node = graph
                    .nodes
                    .last_entry()
                    .filter(|last| *last.key() == node_id)
                    .ok_or(NON_CANONICAL)?
                    .into_mut();
                if node.revision != sequence {
                    return Err(NON_CANONICAL);
                }
                node.revision = revision;
                Ok(Phase::Nodes)
            }
            GraphEntry::EdgeRevision { edge_id, revision }
                if phase == Phase::Edges
                    && revision < sequence
                    && !graph.segments.contains_key(&edge_id)
                    && graph.edge_expiry.get(edge_id).is_none() =>
            {
                let edge = graph
                    .edges
                    .last_entry()
                    .filter(|last| *last.key() == edge_id)
                    .ok_or(NON_CANONICAL)?
                    .into_mut();
                if edge.revision != sequence {
                    return Err(NON_CANONICAL);
                }
                edge.revision = revision;
                Ok(Phase::Edges)
            }
            // Gap 3: a deadline directly follows the entity it belongs to.
            GraphEntry::NodeExpiry {
                node_id,
                expires_at_ms: Some(deadline),
            } if phase == Phase::Nodes
                && graph.nodes.last_key_value().map(|(id, _)| *id) == Some(node_id)
                && graph.node_expiry.get(node_id).is_none() =>
            {
                graph.node_expiry.set(node_id, Some(deadline));
                Ok(Phase::Nodes)
            }
            GraphEntry::EdgeExpiry {
                edge_id,
                expires_at_ms: Some(deadline),
            } if phase == Phase::Edges
                && graph.edges.last_key_value().map(|(id, _)| *id) == Some(edge_id)
                && graph.edge_expiry.get(edge_id).is_none() =>
            {
                graph.edge_expiry.set(edge_id, Some(deadline));
                Ok(Phase::Edges)
            }
            GraphEntry::Attach {
                node_id,
                collection,
                record_id,
            } => {
                if !graph.nodes.contains_key(&node_id) {
                    return Err(GraphError::NodeNotFound(node_id));
                }
                let ascending = graph
                    .attachments
                    .last_key_value()
                    .is_none_or(|(last, map)| {
                        *last < node_id
                            || (*last == node_id
                                && map.last_key_value().is_some_and(|(c, _)| *c < collection))
                    });
                if !ascending {
                    return Err(GraphError::NodeAlreadyAttached {
                        node: node_id,
                        collection,
                    });
                }
                if let Some((graph, node)) = self.attachment_owners.get(&(collection, record_id)) {
                    return Err(GraphError::RecordAlreadyAttached {
                        collection,
                        record: record_id,
                        graph: *graph,
                        node: *node,
                    });
                }
                graph
                    .attachments
                    .entry(node_id)
                    .or_default()
                    .insert(collection, record_id);
                self.attachment_owners
                    .insert((collection, record_id), (graph.id, node_id));
                Ok(Phase::Attachments)
            }
            _ => Err(NON_CANONICAL),
        }
    }

    /// Completes a graph at its high-water entry: adjacency lists are
    /// sorted, declared rules checked and the graph becomes live.
    fn close(
        &mut self,
        mut graph: Graph,
        next_node_id: u64,
        next_edge_id: u64,
    ) -> Result<(), GraphError> {
        if next_node_id < graph.next_node_id || next_edge_id < graph.next_edge_id {
            return Err(GraphError::HighWaterDecrease);
        }
        graph.next_node_id = next_node_id;
        graph.next_edge_id = next_edge_id;
        for entries in graph
            .out_edges
            .values_mut()
            .chain(graph.in_edges.values_mut())
        {
            entries.sort_unstable();
        }
        if !graph.schema.is_empty() {
            schema::check_graph(&graph)?;
        }
        self.names.insert(graph.name.clone(), graph.id);
        self.graphs.insert(graph.id, graph);
        Ok(())
    }
}

impl Graph {
    /// Adds a snapshot edge: IDs strictly ascending, live endpoints and a
    /// unique key.
    fn load_edge(&mut self, edge: GraphEdge) -> Result<(), GraphError> {
        if self
            .edges
            .last_key_value()
            .is_some_and(|(last, _)| *last >= edge.id)
        {
            return Err(GraphError::EdgeIdUnavailable(edge.id));
        }
        for endpoint in [edge.source, edge.destination] {
            if !self.nodes.contains_key(&endpoint) {
                return Err(GraphError::NodeNotFound(endpoint));
            }
        }
        if let Some(key) = &edge.key
            && self.edge_keys.contains_key(key)
        {
            return Err(GraphError::EdgeKeyExists(key.clone()));
        }
        new_id(&mut self.next_edge_id, edge.id.0)?;
        self.push_edge(edge);
        Ok(())
    }

    /// [`Graph::insert_edge`] without keeping adjacency lists sorted; the
    /// caller sorts them once all edges are in.
    fn push_edge(&mut self, edge: GraphEdge) {
        if let Some(key) = &edge.key {
            self.edge_keys.insert(key.clone(), edge.id);
        }
        let relationship = match self.relationships.get_key_value(&edge.relationship) {
            Some((symbol, _)) => Arc::clone(symbol),
            None => Arc::new(edge.relationship.clone()),
        };
        *self
            .relationships
            .entry(Arc::clone(&relationship))
            .or_default() += 1;
        let entry = (relationship, edge.id);
        self.out_edges
            .entry(edge.source)
            .or_default()
            .push(entry.clone());
        self.in_edges
            .entry(edge.destination)
            .or_default()
            .push(entry);
        self.edges.insert(edge.id, edge);
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::model::PropertyValue;
    use super::super::super::schema::{
        LabelDefinition, PropertyDefinition, PropertyIndexKind, PropertyType,
    };
    use super::super::super::testkit::{hub_graph, int, props, random_graph, set};
    use super::*;

    /// The canonical snapshot of `state` in bodies of at most `chunk`
    /// entries, in the order the checkpoint image writer emits them. The
    /// states here have no temporal edge, whose restated revision only a
    /// snapshot (not replay) accepts.
    fn snapshot_bodies(state: &GraphState, chunk: usize) -> Vec<GraphBody> {
        let mut bodies = Vec::new();
        for graph in state.graphs() {
            let mut entries = vec![GraphEntry::CreateGraph {
                name: graph.name().into(),
            }];
            if !graph.schema().is_empty() {
                entries.push(GraphEntry::PutSchema {
                    schema: graph.schema().clone(),
                });
            }
            for node in graph.nodes() {
                entries.push(GraphEntry::PutNode {
                    node_id: node.id,
                    key: node.key.clone(),
                    labels: node.labels.clone(),
                    properties: node.properties.clone(),
                });
                if let Some(deadline) = graph.node_expiry(node.id) {
                    entries.push(GraphEntry::NodeExpiry {
                        node_id: node.id,
                        expires_at_ms: Some(deadline),
                    });
                }
            }
            for edge in graph.edges() {
                entries.push(graph.edge_snapshot_entry(edge, 0));
                if let Some(deadline) = graph.edge_expiry(edge.id) {
                    entries.push(GraphEntry::EdgeExpiry {
                        edge_id: edge.id,
                        expires_at_ms: Some(deadline),
                    });
                }
            }
            for node in graph.nodes() {
                entries.extend(graph.attachments(node.id).map(|(collection, record_id)| {
                    GraphEntry::Attach {
                        node_id: node.id,
                        collection,
                        record_id,
                    }
                }));
            }
            entries.push(GraphEntry::GraphHighWater {
                next_node_id: graph.next_node_id(),
                next_edge_id: graph.next_edge_id(),
            });
            bodies.extend(entries.chunks(chunk).map(|entries| GraphBody {
                graph_id: graph.id(),
                entries: entries.to_vec(),
            }));
        }
        bodies
    }

    fn replayed(sequence: u64, bodies: &[GraphBody]) -> GraphState {
        let mut state = GraphState::new();
        for body in bodies {
            state.apply_at(sequence, body, true).unwrap();
        }
        state
    }

    fn person(id: u64, key: &str, age: i64) -> GraphEntry {
        GraphEntry::PutNode {
            node_id: NodeId(id),
            key: key.into(),
            labels: set(&["Person"]),
            properties: props(&[
                ("age", int(age)),
                ("email", PropertyValue::String(format!("{key}@example.com"))),
            ]),
        }
    }

    fn edge(id: u64, source: u64, relationship: &str, destination: u64) -> GraphEntry {
        GraphEntry::PutEdge {
            edge_id: EdgeId(id),
            source: NodeId(source),
            destination: NodeId(destination),
            relationship: relationship.into(),
            key: Some(format!("e{id}")),
            properties: Properties::new(),
        }
    }

    /// Graph 1 (`people`) with a schema (unique and range-indexed
    /// properties), several relationship types, gaps in its IDs and
    /// attachments in two collections.
    fn add_schema_graph(state: &mut GraphState) {
        let schema = GraphSchema::default().label(
            "Person",
            LabelDefinition::new("a person")
                .property(
                    "age",
                    PropertyDefinition::new(PropertyType::Integer).index(PropertyIndexKind::Range),
                )
                .property(
                    "email",
                    PropertyDefinition::new(PropertyType::String)
                        .required()
                        .unique(),
                ),
        );
        let body = GraphBody {
            graph_id: GraphId(1),
            entries: vec![
                GraphEntry::CreateGraph {
                    name: "people".into(),
                },
                GraphEntry::PutSchema { schema },
                person(0, "ann", 31),
                person(2, "bob", 27),
                person(5, "cid", 31),
                edge(0, 0, "KNOWS", 2),
                edge(3, 2, "KNOWS", 5),
                edge(4, 0, "LIKES", 5),
                edge(9, 5, "KNOWS", 0),
                edge(10, 0, "KNOWS", 0),
                GraphEntry::Attach {
                    node_id: NodeId(0),
                    collection: 0,
                    record_id: 7,
                },
                GraphEntry::Attach {
                    node_id: NodeId(0),
                    collection: 3,
                    record_id: 7,
                },
                GraphEntry::Attach {
                    node_id: NodeId(5),
                    collection: 0,
                    record_id: 8,
                },
                GraphEntry::GraphHighWater {
                    next_node_id: 9,
                    next_edge_id: 12,
                },
            ],
        };
        let sequence = state.last_sequence() + 1;
        state.apply(sequence, &body).unwrap();
    }

    /// Deadlines on some of graph 1's nodes and edges.
    fn add_deadlines(state: &mut GraphState) {
        let body = GraphBody {
            graph_id: GraphId(1),
            entries: vec![
                GraphEntry::NodeExpiry {
                    node_id: NodeId(2),
                    expires_at_ms: Some(5),
                },
                GraphEntry::NodeExpiry {
                    node_id: NodeId(5),
                    expires_at_ms: Some(u64::MAX),
                },
                GraphEntry::EdgeExpiry {
                    edge_id: EdgeId(0),
                    expires_at_ms: Some(7),
                },
                GraphEntry::EdgeExpiry {
                    edge_id: EdgeId(10),
                    expires_at_ms: Some(0),
                },
            ],
        };
        let sequence = state.last_sequence() + 1;
        state.apply(sequence, &body).unwrap();
    }

    #[test]
    fn snapshot_load_equals_replaying_the_same_bodies() {
        let mut states: Vec<GraphState> = (0..24).map(|seed| random_graph(seed).state).collect();
        states.push(hub_graph(40, 3000).state);
        let mut with_schema = random_graph(99).state;
        add_schema_graph(&mut with_schema);
        states.push(with_schema);
        let mut only_schema = GraphState::new();
        add_schema_graph(&mut only_schema);
        states.push(only_schema);
        let mut with_deadlines = GraphState::new();
        add_schema_graph(&mut with_deadlines);
        add_deadlines(&mut with_deadlines);
        states.push(with_deadlines);
        states.push(GraphState::new());
        for state in states {
            for chunk in [1, 3, MAX_BATCH_ENTRIES_FOR_TESTS] {
                let bodies = snapshot_bodies(&state, chunk);
                let floor = state.last_sequence() + 5;
                let expected = replayed(floor, &bodies);
                let built = GraphState::from_snapshot(floor, bodies).unwrap();
                assert_eq!(built, expected);
                built.check_invariants().unwrap();
                assert_eq!(built.last_sequence(), expected.last_sequence());
            }
        }
    }

    const MAX_BATCH_ENTRIES_FOR_TESTS: usize = super::super::super::limits::MAX_BATCH_ENTRIES;

    /// Loads `bodies` one at a time through a [`SnapshotBuilder`].
    fn built(sequence: u64, bodies: Vec<GraphBody>) -> Result<GraphState, GraphError> {
        let mut builder = SnapshotBuilder::new(sequence);
        for body in bodies {
            builder.push(body)?;
        }
        builder.finish()
    }

    /// `bodies` re-cut at the `cuts` entry counts: every body of a graph is
    /// split after each multiple of the next cut, cycling through `cuts`.
    fn recut(bodies: &[GraphBody], cuts: &[usize]) -> Vec<GraphBody> {
        let mut out: Vec<GraphBody> = Vec::new();
        let mut next = cuts.iter().copied().cycle();
        for body in bodies {
            let mut entries = body.entries.as_slice();
            while !entries.is_empty() {
                let take = next.next().unwrap().clamp(1, entries.len());
                out.push(GraphBody {
                    graph_id: body.graph_id,
                    entries: entries[..take].to_vec(),
                });
                entries = &entries[take..];
            }
        }
        out
    }

    #[test]
    fn snapshot_builder_equals_one_load_across_body_boundaries() {
        let mut states: Vec<GraphState> = (0..12).map(|seed| random_graph(seed).state).collect();
        let mut with_deadlines = GraphState::new();
        add_schema_graph(&mut with_deadlines);
        add_deadlines(&mut with_deadlines);
        states.push(with_deadlines);
        states.push(GraphState::new());
        for state in states {
            let whole = snapshot_bodies(&state, usize::MAX);
            let floor = state.last_sequence() + 5;
            let expected = GraphState::from_snapshot(floor, whole.clone()).unwrap();
            assert_eq!(expected, replayed(floor, &whole));
            for cuts in [&[1][..], &[2], &[3, 1, 7], &[5, 2], &[64]] {
                let state = built(floor, recut(&whole, cuts)).unwrap();
                assert_eq!(state, expected, "cuts {cuts:?}");
                assert_eq!(state.last_sequence(), expected.last_sequence());
            }
        }
        // A snapshot the one-shot load refuses is refused wherever its
        // bodies are cut, and so is one that ends inside a graph.
        let mut state = GraphState::new();
        add_schema_graph(&mut state);
        let canonical = snapshot_bodies(&state, usize::MAX);
        let entries = canonical[0].entries.clone();
        let edited = |edit: &dyn Fn(&mut Vec<GraphEntry>)| {
            let mut entries = entries.clone();
            edit(&mut entries);
            vec![GraphBody {
                graph_id: GraphId(1),
                entries,
            }]
        };
        let refused = [
            edited(&|e| e.truncate(e.len() - 1)),
            edited(&|e| e[3] = person(0, "bob", 27)),
            edited(&|e| e.insert(5, GraphEntry::DeleteNode { node_id: NodeId(2) })),
            edited(&|e| e.insert(3, e[1].clone())),
            edited(&|e| {
                let last = e.len() - 1;
                e.insert(last + 1, person(20, "zed", 1));
            }),
        ];
        for bodies in refused {
            assert!(GraphState::from_snapshot(50, bodies.clone()).is_err());
            for cut in 1..bodies[0].entries.len() {
                assert!(built(50, recut(&bodies, &[cut])).is_err(), "cut {cut}");
            }
        }
        assert_eq!(
            built(50, Vec::new()).unwrap(),
            GraphState::from_snapshot(50, []).unwrap()
        );
    }

    #[test]
    fn snapshot_rejects_inconsistent_or_non_canonical_bodies() {
        let mut state = GraphState::new();
        add_schema_graph(&mut state);
        let canonical = snapshot_bodies(&state, usize::MAX);
        let entries = canonical[0].entries.clone();
        let body = |entries: Vec<GraphEntry>| {
            vec![GraphBody {
                graph_id: GraphId(1),
                entries,
            }]
        };
        let replace = |index: usize, entry: GraphEntry| {
            let mut changed = entries.clone();
            changed[index] = entry;
            body(changed)
        };
        let remove = |index: usize| {
            let mut changed = entries.clone();
            changed.remove(index);
            body(changed)
        };
        let insert = |index: usize, entry: GraphEntry| {
            let mut changed = entries.clone();
            changed.insert(index, entry);
            body(changed)
        };
        let high_water = entries.len() - 1;
        let cases: Vec<(&str, Vec<GraphBody>)> = vec![
            ("no create", remove(0)),
            ("no high water", remove(high_water)),
            ("node IDs not ascending", replace(3, person(0, "bob", 27))),
            ("duplicate node key", replace(3, person(3, "ann", 27))),
            (
                "schema violation",
                insert(5, person(6, "dan", 1))
                    .into_iter()
                    .map(|mut body| {
                        if let GraphEntry::PutNode { properties, .. } = &mut body.entries[5] {
                            properties.remove("email");
                        }
                        body
                    })
                    .collect(),
            ),
            (
                "unique property repeated",
                insert(
                    5,
                    GraphEntry::PutNode {
                        node_id: NodeId(6),
                        key: "dan".into(),
                        labels: set(&["Person"]),
                        properties: props(&[(
                            "email",
                            PropertyValue::String("ann@example.com".into()),
                        )]),
                    },
                ),
            ),
            ("edge to a missing node", replace(5, edge(0, 0, "KNOWS", 4))),
            ("edge IDs not ascending", replace(6, edge(0, 2, "KNOWS", 5))),
            ("node after edges", insert(6, person(7, "eve", 3))),
            (
                "record attached twice",
                replace(
                    11,
                    GraphEntry::Attach {
                        node_id: NodeId(2),
                        collection: 0,
                        record_id: 7,
                    },
                ),
            ),
            (
                "node attached twice to one collection",
                insert(
                    11,
                    GraphEntry::Attach {
                        node_id: NodeId(0),
                        collection: 0,
                        record_id: 99,
                    },
                ),
            ),
            (
                "attachment of a missing node",
                replace(
                    12,
                    GraphEntry::Attach {
                        node_id: NodeId(4),
                        collection: 0,
                        record_id: 8,
                    },
                ),
            ),
            (
                "high water below a node",
                replace(
                    high_water,
                    GraphEntry::GraphHighWater {
                        next_node_id: 5,
                        next_edge_id: 12,
                    },
                ),
            ),
            (
                "high water below an edge",
                replace(
                    high_water,
                    GraphEntry::GraphHighWater {
                        next_node_id: 9,
                        next_edge_id: 10,
                    },
                ),
            ),
            (
                "mutation entry",
                insert(5, GraphEntry::DeleteNode { node_id: NodeId(2) }),
            ),
            (
                "entry after high water",
                insert(high_water + 1, person(20, "zed", 1)),
            ),
            ("schema after nodes", insert(3, entries[1].clone())),
        ];
        for (name, bodies) in cases {
            assert!(
                GraphState::from_snapshot(50, bodies).is_err(),
                "accepted: {name}"
            );
        }
        // Graphs must ascend and use distinct names.
        let mut twice = canonical.clone();
        twice.extend(canonical.clone());
        assert!(GraphState::from_snapshot(50, twice).is_err());
        let mut renamed = canonical.clone();
        renamed[0].graph_id = GraphId(0);
        let mut descending = canonical.clone();
        descending.extend(renamed);
        assert!(GraphState::from_snapshot(50, descending).is_err());
        assert_eq!(
            GraphState::from_snapshot(50, canonical).unwrap(),
            replayed(50, &snapshot_bodies(&state, usize::MAX))
        );
    }

    /// A deadline is set, appears once and directly follows its node
    /// or edge; reclaims never appear in a snapshot.
    #[test]
    fn snapshot_deadlines_directly_follow_their_entity() {
        let mut state = GraphState::new();
        add_schema_graph(&mut state);
        add_deadlines(&mut state);
        let canonical = snapshot_bodies(&state, usize::MAX);
        let entries = canonical[0].entries.clone();
        let node_expiry = |id, expires_at_ms| GraphEntry::NodeExpiry {
            node_id: NodeId(id),
            expires_at_ms,
        };
        assert_eq!(entries[4], node_expiry(2, Some(5)));
        assert_eq!(entries[6], node_expiry(5, Some(u64::MAX)));
        let changed = |change: &dyn Fn(&mut Vec<GraphEntry>)| {
            let mut changed = entries.clone();
            change(&mut changed);
            vec![GraphBody {
                graph_id: GraphId(1),
                entries: changed,
            }]
        };
        let moved = |from: usize, to: usize| {
            changed(&|entries| {
                let entry = entries.remove(from);
                entries.insert(to, entry);
            })
        };
        let cases: Vec<(&str, Vec<GraphBody>)> = vec![
            (
                "cleared deadline",
                changed(&|e| e[4] = node_expiry(2, None)),
            ),
            (
                "repeated deadline",
                changed(&|e| e.insert(5, node_expiry(2, Some(6)))),
            ),
            (
                "deadline of an earlier node",
                changed(&|e| e[6] = node_expiry(0, Some(1))),
            ),
            ("node deadline among edges", moved(6, 7)),
            ("edge deadline before its edge", moved(8, 7)),
            ("edge deadline after a later edge", moved(13, 12)),
            ("deadline among attachments", moved(13, 14)),
            (
                "reclaim",
                changed(&|e| e.insert(0, GraphEntry::Reclaim { at_ms: 1 })),
            ),
        ];
        for (name, bodies) in cases {
            assert!(
                GraphState::from_snapshot(50, bodies).is_err(),
                "accepted: {name}"
            );
        }
        let built = GraphState::from_snapshot(50, canonical).unwrap();
        assert_eq!(
            built.graph(GraphId(1)).unwrap().node_expiry(NodeId(2)),
            Some(5)
        );
        assert_eq!(built, replayed(50, &snapshot_bodies(&state, usize::MAX)));
    }

    /// `FLAG_GRAPH_REVISIONS`: a restated revision directly follows its
    /// entity (before its deadline), is below the snapshot sequence, and
    /// appears only in snapshots.
    #[test]
    fn snapshot_revisions_directly_follow_their_entity() {
        let mut state = GraphState::new();
        add_schema_graph(&mut state);
        add_deadlines(&mut state);
        let entries = snapshot_bodies(&state, usize::MAX)[0].entries.clone();
        let at =
            |wanted: &dyn Fn(&GraphEntry) -> bool| entries.iter().position(wanted).unwrap() + 1;
        let node2 =
            at(&|e| matches!(e, GraphEntry::PutNode { node_id, .. } if *node_id == NodeId(2)));
        let edge = at(&|e| matches!(e, GraphEntry::PutEdge { .. }));
        let GraphEntry::PutEdge { edge_id, .. } = entries[edge - 1] else {
            unreachable!()
        };
        let node_revision = |id, revision| GraphEntry::NodeRevision {
            node_id: NodeId(id),
            revision,
        };
        let edge_revision = |revision| GraphEntry::EdgeRevision { edge_id, revision };
        let with = |inserts: &[(usize, GraphEntry)]| {
            let mut changed = entries.clone();
            for (index, entry) in inserts.iter().rev() {
                changed.insert(*index, entry.clone());
            }
            vec![GraphBody {
                graph_id: GraphId(1),
                entries: changed,
            }]
        };
        let canonical = with(&[(node2, node_revision(2, 7)), (edge, edge_revision(9))]);
        let built = GraphState::from_snapshot(50, canonical.clone()).unwrap();
        let graph = built.graph(GraphId(1)).unwrap();
        assert_eq!(graph.node(NodeId(2)).unwrap().revision, 7);
        assert_eq!(graph.edge(edge_id).unwrap().revision, 9);
        assert_eq!(
            graph.node_expiry(NodeId(2)),
            Some(5),
            "deadline still loads"
        );
        let cases: Vec<(&str, Vec<GraphBody>)> = vec![
            (
                "revision at the sequence",
                with(&[(node2, node_revision(2, 50))]),
            ),
            ("zero revision", with(&[(node2, node_revision(2, 0))])),
            (
                "repeated revision",
                with(&[(node2, node_revision(2, 7)), (node2, node_revision(2, 6))]),
            ),
            (
                "revision of another node",
                with(&[(node2, node_revision(1, 7))]),
            ),
            (
                "revision after its deadline",
                with(&[(node2 + 1, node_revision(2, 7))]),
            ),
            (
                "node revision among edges",
                with(&[(edge, node_revision(2, 7))]),
            ),
            (
                "edge revision among nodes",
                with(&[(node2, edge_revision(9))]),
            ),
            (
                "revision before any entity",
                with(&[(1, node_revision(2, 7))]),
            ),
        ];
        for (name, bodies) in cases {
            assert!(
                GraphState::from_snapshot(50, bodies).is_err(),
                "accepted: {name}"
            );
        }
        // Replay (op 12) never accepts a restated revision.
        let mut replay = GraphState::new();
        assert!(replay.apply_at(50, &canonical[0], true).is_err());
    }
}

use std::collections::{BTreeMap, BTreeSet};

/// Computes Tarjan strongly connected components over a directed graph.
/// Returns all SCCs with size >= 2 (i.e. genuine dependency cycles).
pub fn find_cycles(graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    struct State<'a> {
        graph: &'a BTreeMap<String, BTreeSet<String>>,
        index: usize,
        indices: BTreeMap<&'a str, usize>,
        lowlink: BTreeMap<&'a str, usize>,
        stack: Vec<&'a str>,
        on_stack: BTreeSet<&'a str>,
        cycles: Vec<Vec<String>>,
    }

    fn strongconnect<'a>(v: &'a str, st: &mut State<'a>) {
        st.indices.insert(v, st.index);
        st.lowlink.insert(v, st.index);
        st.index += 1;
        st.stack.push(v);
        st.on_stack.insert(v);

        if let Some(neighbors) = st.graph.get(v) {
            for w in neighbors {
                let w = w.as_str();
                if !st.graph.contains_key(w) {
                    continue;
                }
                if !st.indices.contains_key(w) {
                    strongconnect(w, st);
                    let lw = st.lowlink[w];
                    let lv = st.lowlink.get_mut(v).unwrap();
                    if lw < *lv {
                        *lv = lw;
                    }
                } else if st.on_stack.contains(w) {
                    let iw = st.indices[w];
                    let lv = st.lowlink.get_mut(v).unwrap();
                    if iw < *lv {
                        *lv = iw;
                    }
                }
            }
        }

        if st.lowlink[v] == st.indices[v] {
            let mut scc = Vec::new();
            while let Some(w) = st.stack.pop() {
                st.on_stack.remove(w);
                scc.push(w.to_string());
                if w == v {
                    break;
                }
            }
            if scc.len() >= 2 {
                scc.sort();
                st.cycles.push(scc);
            }
        }
    }

    let mut st = State {
        graph,
        index: 0,
        indices: BTreeMap::new(),
        lowlink: BTreeMap::new(),
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        cycles: Vec::new(),
    };

    for v in graph.keys() {
        if !st.indices.contains_key(v.as_str()) {
            strongconnect(v.as_str(), &mut st);
        }
    }

    st.cycles
        .sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    st.cycles
}

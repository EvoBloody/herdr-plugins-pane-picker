use std::collections::HashMap;

#[derive(Debug)]
pub struct Hints {
    pub codes: HashMap<String, String>,
    alphabet: Vec<char>,
    free: Vec<String>,
}
impl Hints {
    pub fn new(filters: bool) -> Self {
        let letters = ('a'..='z')
            .filter(|c| !"cghijmz".contains(*c) && (!filters || !"abdiw".contains(*c)))
            .collect();
        Self::from_letters(letters)
    }
    fn from_letters(alphabet: Vec<char>) -> Self {
        Self {
            codes: HashMap::new(),
            free: alphabet.iter().map(char::to_string).collect(),
            alphabet,
        }
    }
    pub fn sync(&mut self, ids: &[String]) {
        use rand::seq::SliceRandom;
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        let new = ids
            .iter()
            .filter(|id| !self.codes.contains_key(*id) && seen.insert((*id).clone()))
            .collect::<Vec<_>>();
        // Only free prefixes are split; assigned and retired hints never change.
        // Keep a spare leaf so new targets can grow without stealing any code.
        while self.free.len() <= new.len() {
            let index = self
                .free
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| p.len())
                .map(|(i, _)| i)
                .expect("nonempty hint alphabet");
            let prefix = self.free.swap_remove(index);
            self.free
                .extend(self.alphabet.iter().map(|c| format!("{prefix}{c}")));
        }
        self.free.shuffle(&mut rand::thread_rng());
        for id in new {
            self.codes
                .insert(id.clone(), self.free.pop().expect("reserved hint capacity"));
        }
    }
    pub fn code(&self, id: &str) -> Option<&str> {
        self.codes.get(id).map(String::as_str)
    }
    pub fn candidate_letters(&self) -> String {
        self.alphabet.iter().collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("p{i}")).collect()
    }
    fn prefix_free(h: &Hints) {
        let codes = h.codes.values().collect::<Vec<_>>();
        for (i, a) in codes.iter().enumerate() {
            for (j, b) in codes.iter().enumerate() {
                if i != j {
                    assert!(!b.starts_with(a.as_str()), "{a} prefixes {b}");
                }
            }
        }
    }
    #[test]
    fn hundreds_of_targets_have_unique_prefix_free_hints() {
        let mut h = Hints::new(false);
        h.sync(&ids(500));
        assert_eq!(h.codes.len(), 500);
        prefix_free(&h);
        assert!(h.codes.values().map(String::len).max().unwrap() <= 3);
    }
    #[test]
    fn add_remove_does_not_reassign_existing_or_retired_codes() {
        let mut h = Hints::new(false);
        h.sync(&ids(10));
        let before = h.codes.clone();
        h.sync(&ids(100));
        for (id, c) in &before {
            assert_eq!(h.code(id), Some(c.as_str()));
        }
        let old = h.codes.clone();
        h.sync(&["new".to_owned()]);
        assert!(!old.values().any(|c| Some(c.as_str()) == h.code("new")));
        prefix_free(&h);
    }
    #[test]
    fn filters_reserve_letters_in_every_hint_position() {
        let mut h = Hints::new(true);
        h.sync(&ids(200));
        assert_eq!(h.codes.len(), 200);
        for code in h.codes.values() {
            assert!(!code.chars().any(|c| "abdiw".contains(c)));
        }
        assert!(!h.candidate_letters().chars().any(|c| "cghijmz".contains(c)));
    }
    #[test]
    fn disabling_filters_restores_compatible_letters() {
        let h = Hints::new(false);
        for c in "abdw".chars() {
            assert!(h.candidate_letters().contains(c));
        }
        assert!(!h.candidate_letters().contains('i'));
        assert!(h.candidate_letters().contains('s'));
    }
    #[test]
    fn initial_reserve_supports_growth_with_small_alphabet() {
        let mut h = Hints::from_letters(vec!['d', 's']);
        h.sync(&ids(12));
        assert_eq!(h.codes.len(), 12);
        prefix_free(&h);
        let old = h.codes.clone();
        h.sync(&ids(30));
        prefix_free(&h);
        for (id, c) in old {
            assert_eq!(h.code(&id), Some(c.as_str()));
        }
    }
}

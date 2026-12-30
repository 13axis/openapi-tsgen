//! `shared_shapes`: object types written more than once become one `type S1 = { … }` alias.
//! An alias of a type literal is the literal to TypeScript, so the types stay the same.

use std::collections::HashMap;
use std::mem;

use crate::ts::{Member, MemberKind, Ty, Writer, deprecated_doc};

/// Replaces repeated object types under `roots` with `Ty::Shape(n)`, and returns the shapes:
/// `S1` first. With `minify`, shapes differing only in comments that minified output leaves out
/// are the same shape.
pub fn share(mut roots: Vec<&mut Vec<Member>>, minify: bool) -> Vec<Ty> {
    // Every distinct object type gets an id, nested ones before the type they are in. Until the
    // end, `Ty::Shape` holds that id.
    let mut interner = Interner {
        ids: HashMap::new(),
        minify,
    };
    for root in &mut roots {
        interner.members(root);
    }
    let mut bodies = vec![Vec::new(); interner.ids.len()];
    for (body, id) in interner.ids {
        bodies[id] = body;
    }

    // A shape inside a repeated shape counts once: it will be written once.
    let mut uses = vec![0; bodies.len()];
    for members in bodies.iter_mut().chain(roots.iter_mut().map(|r| &mut **r)) {
        visit_members(members, &mut |ty| count(ty, &mut uses));
    }

    let mut shared = Vec::new();
    let mut resolved: Vec<Ty> = Vec::with_capacity(bodies.len());
    for (id, mut body) in bodies.into_iter().enumerate() {
        visit_members(&mut body, &mut |ty| resolve(ty, &uses, &mut resolved));
        let object = Ty::Object(body);
        let number = shared.len() + 1;
        resolved.push(if uses[id] > 1 && saves(&object, number, uses[id]) {
            shared.push(object);
            Ty::Shape(number)
        } else {
            object
        });
    }
    for root in roots {
        visit_members(root, &mut |ty| resolve(ty, &uses, &mut resolved));
    }
    shared
}

struct Interner {
    ids: HashMap<Vec<Member>, usize>,
    minify: bool,
}

impl Interner {
    fn members(&mut self, members: &mut [Member]) {
        if self.minify {
            for member in members.iter_mut() {
                member.doc = member.doc.as_deref().and_then(deprecated_doc);
            }
        }
        visit_members(members, &mut |ty| self.ty(ty));
    }

    fn ty(&mut self, ty: &mut Ty) {
        match ty {
            Ty::Object(members) if !members.is_empty() => {
                self.members(members);
                let next = self.ids.len();
                let id = *self.ids.entry(mem::take(members)).or_insert(next);
                *ty = Ty::Shape(id);
            }
            _ => visit(ty, &mut |ty| self.ty(ty)),
        }
    }
}

fn count(ty: &mut Ty, uses: &mut [usize]) {
    match ty {
        Ty::Shape(id) => uses[*id] += 1,
        _ => visit(ty, &mut |ty| count(ty, uses)),
    }
}

/// Puts what each id became in its place: a shared shape's number, or the object itself.
fn resolve(ty: &mut Ty, uses: &[usize], resolved: &mut [Ty]) {
    match *ty {
        Ty::Shape(id) if uses[id] == 1 => *ty = mem::replace(&mut resolved[id], Ty::Never),
        Ty::Shape(id) => *ty = resolved[id].clone(),
        _ => visit(ty, &mut |ty| resolve(ty, uses, resolved)),
    }
}

/// Whether the alias and its references are shorter than the copies, both minified.
fn saves(object: &Ty, number: usize, uses: usize) -> bool {
    let mut writer = Writer::new(true);
    writer.ty(object);
    let body = writer.finish().len();
    let name = format!("S{number}").len();
    "type =;".len() + name + body + uses * name < uses * body
}

fn visit(ty: &mut Ty, f: &mut dyn FnMut(&mut Ty)) {
    match ty {
        Ty::Ref(_, types) | Ty::Tuple(types) | Ty::Union(types) | Ty::Intersection(types) => {
            types.iter_mut().for_each(f);
        }
        Ty::Array(ty) | Ty::Index(ty, _) => f(ty),
        Ty::Object(members) => visit_members(members, f),
        Ty::String
        | Ty::Number
        | Ty::Boolean
        | Ty::Null
        | Ty::Unknown
        | Ty::Never
        | Ty::Undefined
        | Ty::Literal(_)
        | Ty::Shape(_) => {}
    }
}

fn visit_members(members: &mut [Member], f: &mut dyn FnMut(&mut Ty)) {
    for member in members {
        match &mut member.kind {
            MemberKind::Property { ty, .. } => f(ty),
            MemberKind::Index { key, ty, .. } => {
                f(key);
                f(ty);
            }
        }
    }
}

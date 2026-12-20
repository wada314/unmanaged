#![cfg(feature = "derive")]
//! Integration tests for `#[derive(CloneIn, DefaultIn, DeallocateIn)]`.

use ::allocator_api2::alloc::{AllocError, Allocator, Global};
use ::core::alloc::Layout;
use ::core::cell::Cell;
use ::core::marker::PhantomData;
use ::core::ptr::NonNull;
use ::unmanaged::{
    CloneIn, DeallocateIn, DefaultIn, String, UnmanagedBox, UnmanagedString, UnmanagedVec,
};

/// Forwards to `Global` and counts allocate/deallocate calls.
/// Deliberately neither `Copy` nor `Clone`.
struct CountingAllocator {
    allocations: Cell<usize>,
    deallocations: Cell<usize>,
}

impl CountingAllocator {
    fn new() -> Self {
        Self {
            allocations: Cell::new(0),
            deallocations: Cell::new(0),
        }
    }

    fn assert_balanced(&self) {
        assert_eq!(
            self.allocations.get(),
            self.deallocations.get(),
            "allocations {}, deallocations {}",
            self.allocations.get(),
            self.deallocations.get()
        );
    }
}

// SAFETY: every allocation is obtained from `Global` and freed with the same
// layout through `Global`; this type only wraps that allocator.
unsafe impl Allocator for CountingAllocator {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        self.allocations.set(self.allocations.get() + 1);
        Global.allocate(layout)
    }

    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        self.deallocations.set(self.deallocations.get() + 1);
        // SAFETY: `ptr` was handed out by `Global` via this allocator.
        unsafe { Global.deallocate(ptr, layout) }
    }
}

fn push_str<A: Allocator + Clone>(dst: &mut UnmanagedString<A>, alloc: A, s: &str) {
    // SAFETY: caller guarantees `alloc` owns `dst`.
    unsafe { dst.with_alloc(alloc) }.push_str(s);
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct NamedRecord<A: Allocator> {
    id: u32,
    name: UnmanagedString<A>,
    tags: UnmanagedVec<UnmanagedString<A>, A>,
    boxed: UnmanagedBox<u64, A>,
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct TupleRecord<A: Allocator>(u32, UnmanagedString<A>);

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct UnitStruct;

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct EmptyNamed {}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct EmptyTuple();

#[test]
fn named_tuple_unit_and_empty_structs_round_trip() {
    let alloc_a = CountingAllocator::new();
    let alloc_b = CountingAllocator::new();

    let mut named = NamedRecord::<&CountingAllocator>::default_in(&alloc_a);
    assert_eq!(named.id, 0);
    assert_eq!(&*named.name, "");
    assert!(named.tags.is_empty());
    assert_eq!(*named.boxed, 0);
    named.id = 42;
    *named.boxed = 123;
    push_str(&mut named.name, &alloc_a, "alpha");
    {
        // SAFETY: `&alloc_a` owns `named.tags`.
        let mut g = unsafe { named.tags.with_alloc(&alloc_a) };
        g.push(UnmanagedString::from_string(String::from_str_in(
            "one", &alloc_a,
        )));
        g.push(UnmanagedString::from_string(String::from_str_in(
            "two", &alloc_a,
        )));
    }

    let same_clone = named.clone_in(&alloc_a);
    let cross_clone = named.clone_in(&alloc_b);
    assert_eq!(same_clone.id, 42);
    assert_eq!(&*same_clone.name, "alpha");
    assert_eq!(same_clone.tags.len(), 2);
    assert_eq!(&*same_clone.tags[0], "one");
    assert_eq!(&*same_clone.tags[1], "two");
    assert_eq!(*same_clone.boxed, 123);
    assert_eq!(cross_clone.id, 42);
    assert_eq!(&*cross_clone.name, "alpha");
    assert_eq!(&*cross_clone.tags[0], "one");
    assert_eq!(&*cross_clone.tags[1], "two");
    assert_eq!(*cross_clone.boxed, 123);

    // SAFETY: each record is released with the allocator that owns its buffers.
    unsafe {
        named.deallocate_in(&&alloc_a);
        same_clone.deallocate_in(&&alloc_a);
        cross_clone.deallocate_in(&&alloc_b);
    }

    let mut tup = TupleRecord::<&CountingAllocator>::default_in(&alloc_a);
    tup.0 = 7;
    push_str(&mut tup.1, &alloc_a, "tuple");
    let tup_clone = tup.clone_in(&alloc_b);
    assert_eq!(tup_clone.0, 7);
    assert_eq!(&*tup_clone.1, "tuple");
    // SAFETY: each tuple is released with the allocator that owns its buffers.
    unsafe {
        tup.deallocate_in(&&alloc_a);
        tup_clone.deallocate_in(&&alloc_b);
    }

    let unit = UnitStruct::default_in(&alloc_a);
    let unit_clone = unit.clone_in(&alloc_b);
    // SAFETY: unit struct owns no buffers.
    unsafe {
        unit.deallocate_in(&&alloc_a);
        unit_clone.deallocate_in(&&alloc_b);
    }

    let empty_named = EmptyNamed::default_in(&alloc_a);
    let empty_named_clone = empty_named.clone_in(&alloc_b);
    // SAFETY: empty struct owns no buffers.
    unsafe {
        empty_named.deallocate_in(&&alloc_a);
        empty_named_clone.deallocate_in(&&alloc_b);
    }

    let empty_tuple = EmptyTuple::default_in(&alloc_a);
    let empty_tuple_clone = empty_tuple.clone_in(&alloc_b);
    // SAFETY: empty tuple struct owns no buffers.
    unsafe {
        empty_tuple.deallocate_in(&&alloc_a);
        empty_tuple_clone.deallocate_in(&&alloc_b);
    }

    alloc_a.assert_balanced();
    alloc_b.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct Node<T, A: Allocator = Global> {
    value: T,
    label: UnmanagedString<A>,
}

#[test]
fn generic_struct_with_default_allocator_param() {
    let alloc = CountingAllocator::new();
    let mut node = Node::<u64, &CountingAllocator>::default_in(&alloc);
    node.value = 99;
    push_str(&mut node.label, &alloc, "node");
    let cloned = node.clone_in(&alloc);
    assert_eq!(cloned.value, 99);
    assert_eq!(&*cloned.label, "node");
    // SAFETY: `&alloc` owns both nodes.
    unsafe {
        node.deallocate_in(&&alloc);
        cloned.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct Tree<A: Allocator> {
    label: UnmanagedString<A>,
    children: UnmanagedVec<Tree<A>, A>,
}

#[test]
fn recursive_struct_clones_and_deallocates() {
    let alloc_a = CountingAllocator::new();
    let alloc_b = CountingAllocator::new();

    let mut leaf = Tree::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut leaf.label, &alloc_a, "leaf");

    let mut root = Tree::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut root.label, &alloc_a, "root");
    // SAFETY: `&alloc_a` owns `root.children`.
    unsafe { root.children.with_alloc(&alloc_a) }.push(leaf);

    let cloned = root.clone_in(&alloc_b);
    assert_eq!(&*cloned.label, "root");
    assert_eq!(cloned.children.len(), 1);
    assert_eq!(&*cloned.children[0].label, "leaf");

    // SAFETY: each tree is released with the allocator that owns its buffers.
    unsafe {
        root.deallocate_in(&&alloc_a);
        cloned.deallocate_in(&&alloc_b);
    }
    alloc_a.assert_balanced();
    alloc_b.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct Pair<T, U> {
    first: T,
    second: U,
}

#[test]
fn struct_without_allocator_param_uses_fresh_param() {
    let alloc = CountingAllocator::new();
    let mut pair = Pair::<UnmanagedString<&CountingAllocator>, u16>::default_in(&alloc);
    push_str(&mut pair.first, &alloc, "hi");
    pair.second = 12;
    let cloned = pair.clone_in(&alloc);
    assert_eq!(&*cloned.first, "hi");
    assert_eq!(cloned.second, 12);
    // SAFETY: `&alloc` owns both pairs.
    unsafe {
        pair.deallocate_in(&&alloc);
        cloned.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct WhereAlloc<T, MyAlloc>
where
    MyAlloc: Allocator,
{
    item: T,
    text: UnmanagedString<MyAlloc>,
}

#[test]
fn detects_allocator_param_in_where_clause() {
    let alloc = CountingAllocator::new();
    let mut val = WhereAlloc::<u8, &CountingAllocator>::default_in(&alloc);
    val.item = 5;
    push_str(&mut val.text, &alloc, "where");
    let cloned = val.clone_in(&alloc);
    assert_eq!(cloned.item, 5);
    assert_eq!(&*cloned.text, "where");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        val.deallocate_in(&&alloc);
        cloned.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct Tagged<'a, A: Allocator, const N: usize = 4> {
    tag: &'a str,
    buf: UnmanagedString<A>,
}

#[test]
fn lifetime_and_const_generic_with_default() {
    let alloc = CountingAllocator::new();
    let mut val = Tagged::<&CountingAllocator>::default_in(&alloc);
    val.tag = "static";
    push_str(&mut val.buf, &alloc, "payload");
    let cloned = val.clone_in(&alloc);
    assert_eq!(cloned.tag, "static");
    assert_eq!(&*cloned.buf, "payload");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        val.deallocate_in(&&alloc);
        cloned.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
#[unmanaged(alloc = A1, bound = "")]
struct MultiAlloc<A1: Allocator, A2: Allocator> {
    primary: UnmanagedString<A1>,
    _secondary: PhantomData<A2>,
}

#[test]
fn disambiguates_multiple_allocator_params() {
    let alloc = CountingAllocator::new();
    let mut val = MultiAlloc::<&CountingAllocator, Global>::default_in(&alloc);
    push_str(&mut val.primary, &alloc, "multi");
    let cloned = val.clone_in(&alloc);
    assert_eq!(&*cloned.primary, "multi");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        val.deallocate_in(&&alloc);
        cloned.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
#[unmanaged(alloc = Global)]
struct GlobalOnly {
    text: UnmanagedString<Global>,
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
#[unmanaged(alloc = &'a CountingAllocator)]
struct RefAllocOnly<'a> {
    text: UnmanagedString<&'a CountingAllocator>,
}

#[test]
fn concrete_allocator_and_borrowed_concrete_allocator() {
    let mut g = GlobalOnly::default_in(Global);
    push_str(&mut g.text, Global, "global");
    let g2 = g.clone_in(Global);
    assert_eq!(&*g2.text, "global");
    // SAFETY: `Global` owns both values.
    unsafe {
        g.deallocate_in(&Global);
        g2.deallocate_in(&Global);
    }

    let alloc = CountingAllocator::new();
    let mut r = RefAllocOnly::default_in(&alloc);
    push_str(&mut r.text, &alloc, "borrowed");
    let r2 = r.clone_in(&alloc);
    assert_eq!(&*r2.text, "borrowed");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        r.deallocate_in(&&alloc);
        r2.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

struct NonImpl;

#[derive(CloneIn, DefaultIn, DeallocateIn)]
#[unmanaged(bound = "")]
struct PhantomCarrier<T, A: Allocator> {
    text: UnmanagedString<A>,
    _marker: PhantomData<T>,
}

trait AssocHolder {
    type Item;
}

impl AssocHolder for () {
    type Item = u32;
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
#[unmanaged(
    clone_in(bound = "H::Item: ::unmanaged::CloneIn<A>"),
    default_in(bound = "H::Item: ::unmanaged::DefaultIn<A>"),
    deallocate_in(bound = "H::Item: ::unmanaged::DeallocateIn<A>")
)]
struct AssocStruct<H: AssocHolder, A: Allocator> {
    item: H::Item,
    text: UnmanagedString<A>,
}

#[test]
fn bound_override_and_per_trait_bounds() {
    let alloc = CountingAllocator::new();
    let mut phantom = PhantomCarrier::<NonImpl, &CountingAllocator>::default_in(&alloc);
    push_str(&mut phantom.text, &alloc, "phantom");
    let phantom2 = phantom.clone_in(&alloc);
    assert_eq!(&*phantom2.text, "phantom");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        phantom.deallocate_in(&&alloc);
        phantom2.deallocate_in(&&alloc);
    }

    let mut assoc = AssocStruct::<(), &CountingAllocator>::default_in(&alloc);
    assoc.item = 10;
    push_str(&mut assoc.text, &alloc, "assoc");
    let assoc2 = assoc.clone_in(&alloc);
    assert_eq!(assoc2.item, 10);
    assert_eq!(&*assoc2.text, "assoc");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        assoc.deallocate_in(&&alloc);
        assoc2.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct HygieneFields<A: Allocator> {
    alloc: UnmanagedString<A>,
    r#type: UnmanagedString<A>,
}

#[test]
fn field_named_alloc_and_raw_identifier() {
    let alloc = CountingAllocator::new();
    let mut val = HygieneFields::<&CountingAllocator>::default_in(&alloc);
    push_str(&mut val.alloc, &alloc, "alloc-field");
    push_str(&mut val.r#type, &alloc, "raw-ident");
    let cloned = val.clone_in(&alloc);
    assert_eq!(&*cloned.alloc, "alloc-field");
    assert_eq!(&*cloned.r#type, "raw-ident");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        val.deallocate_in(&&alloc);
        cloned.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct PrivateInner<A: Allocator> {
    text: UnmanagedString<A>,
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
pub struct PublicOuter<A: Allocator> {
    inner: PrivateInner<A>,
}

#[test]
fn public_struct_wrapping_private_struct() {
    let alloc = CountingAllocator::new();
    let mut outer = PublicOuter::<&CountingAllocator>::default_in(&alloc);
    push_str(&mut outer.inner.text, &alloc, "outer");
    let cloned = outer.clone_in(&alloc);
    assert_eq!(&*cloned.inner.text, "outer");
    // SAFETY: `&alloc` owns both values.
    unsafe {
        outer.deallocate_in(&&alloc);
        cloned.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
enum UnitDefaultEnum<A: Allocator> {
    #[unmanaged(default)]
    Empty,
    Tuple(u32, UnmanagedString<A>),
    Named {
        label: UnmanagedString<A>,
        items: UnmanagedVec<u32, A>,
    },
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
enum TupleDefaultEnum<A: Allocator> {
    #[unmanaged(default)]
    Pair(u32, UnmanagedString<A>),
    Other,
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
enum NamedDefaultEnum<A: Allocator> {
    #[unmanaged(default)]
    Data {
        label: UnmanagedString<A>,
        count: u8,
    },
    Other,
}

#[derive(CloneIn, DeallocateIn)]
enum Uninhabited {}

#[test]
fn enums_with_all_variant_shapes() {
    let alloc_a = CountingAllocator::new();
    let alloc_b = CountingAllocator::new();

    let e_unit = UnitDefaultEnum::<&CountingAllocator>::default_in(&alloc_a);
    assert!(matches!(e_unit, UnitDefaultEnum::Empty));
    let e_unit_clone = e_unit.clone_in(&alloc_b);
    assert!(matches!(e_unit_clone, UnitDefaultEnum::Empty));
    // SAFETY: unit variant owns no buffers.
    unsafe {
        e_unit.deallocate_in(&&alloc_a);
        e_unit_clone.deallocate_in(&&alloc_b);
    }

    let mut s = UnmanagedString::default_in(&alloc_a);
    push_str(&mut s, &alloc_a, "tuple-variant");
    let e_tup = UnitDefaultEnum::Tuple(3, s);
    let e_tup_clone = e_tup.clone_in(&alloc_b);
    match &e_tup_clone {
        UnitDefaultEnum::Tuple(n, text) => {
            assert_eq!(*n, 3);
            assert_eq!(&**text, "tuple-variant");
        }
        _ => panic!("expected Tuple variant"),
    }
    // SAFETY: each value is released with its owning allocator.
    unsafe {
        e_tup.deallocate_in(&&alloc_a);
        e_tup_clone.deallocate_in(&&alloc_b);
    }

    let mut label = UnmanagedString::default_in(&alloc_a);
    push_str(&mut label, &alloc_a, "named-variant");
    let mut items = UnmanagedVec::default_in(&alloc_a);
    // SAFETY: `&alloc_a` owns `items`.
    unsafe { items.with_alloc(&alloc_a) }.extend([10, 20]);
    let e_named = UnitDefaultEnum::Named { label, items };
    let e_named_clone = e_named.clone_in(&alloc_b);
    match &e_named_clone {
        UnitDefaultEnum::Named { label, items } => {
            assert_eq!(&**label, "named-variant");
            assert_eq!(&**items, &[10, 20]);
        }
        _ => panic!("expected Named variant"),
    }
    // SAFETY: each value is released with its owning allocator.
    unsafe {
        e_named.deallocate_in(&&alloc_a);
        e_named_clone.deallocate_in(&&alloc_b);
    }

    let mut td = TupleDefaultEnum::<&CountingAllocator>::default_in(&alloc_a);
    if let TupleDefaultEnum::Pair(n, text) = &mut td {
        *n = 8;
        push_str(text, &alloc_a, "td");
    } else {
        panic!("expected Pair variant");
    }
    let td_other = TupleDefaultEnum::<&CountingAllocator>::Other;
    // SAFETY: `&alloc_a` owns `td` and `td_other`.
    unsafe {
        td.deallocate_in(&&alloc_a);
        td_other.deallocate_in(&&alloc_a);
    }

    let mut nd = NamedDefaultEnum::<&CountingAllocator>::default_in(&alloc_a);
    if let NamedDefaultEnum::Data { label, count } = &mut nd {
        push_str(label, &alloc_a, "nd");
        *count = 2;
    } else {
        panic!("expected Data variant");
    }
    let nd_other = NamedDefaultEnum::<&CountingAllocator>::Other;
    // SAFETY: `&alloc_a` owns `nd` and `nd_other`.
    unsafe {
        nd.deallocate_in(&&alloc_a);
        nd_other.deallocate_in(&&alloc_a);
    }

    fn assert_uninhabited_traits<T: CloneIn<Global> + DeallocateIn<Global>>() {}
    assert_uninhabited_traits::<Uninhabited>();

    alloc_a.assert_balanced();
    alloc_b.assert_balanced();
}

#[derive(DeallocateIn)]
struct NonCloneAllocHolder<A: Allocator> {
    text: UnmanagedString<A>,
}

#[test]
fn deallocate_in_does_not_require_clone_on_allocator() {
    let alloc = CountingAllocator::new();
    let holder = NonCloneAllocHolder {
        text: UnmanagedString::default_in(alloc),
    };
    let alloc_ref = CountingAllocator::new();
    // Note: `holder.text` is empty (never allocated), so passing `&alloc_ref`
    // verifies `DeallocateIn<CountingAllocator>` compiles without `Clone`.
    // SAFETY: `holder.text` holds no heap allocation.
    unsafe { holder.deallocate_in(&alloc_ref) };
    alloc_ref.assert_balanced();
}

mod custom_crate_bare {
    use ::unmanaged as my_unmanaged;
    use ::unmanaged::{CloneIn, DeallocateIn, DefaultIn};

    #[derive(CloneIn, DefaultIn, DeallocateIn)]
    #[unmanaged(crate = my_unmanaged)]
    pub struct BarePath<A: ::allocator_api2::alloc::Allocator> {
        pub text: my_unmanaged::UnmanagedString<A>,
    }
}

mod custom_crate_str {
    use ::unmanaged as my_unmanaged;
    use ::unmanaged::{CloneIn, DeallocateIn, DefaultIn};

    #[derive(CloneIn, DefaultIn, DeallocateIn)]
    #[unmanaged(crate = "my_unmanaged")]
    pub struct StrPath<A: ::allocator_api2::alloc::Allocator> {
        pub text: my_unmanaged::UnmanagedString<A>,
    }
}

#[test]
fn custom_crate_path_bare_and_string() {
    let alloc = CountingAllocator::new();

    let mut bare = custom_crate_bare::BarePath::<&CountingAllocator>::default_in(&alloc);
    push_str(&mut bare.text, &alloc, "bare");
    let bare2 = bare.clone_in(&alloc);
    assert_eq!(&*bare2.text, "bare");

    let mut str_path = custom_crate_str::StrPath::<&CountingAllocator>::default_in(&alloc);
    push_str(&mut str_path.text, &alloc, "str");
    let str_path2 = str_path.clone_in(&alloc);
    assert_eq!(&*str_path2.text, "str");

    // SAFETY: `&alloc` owns all four values.
    unsafe {
        bare.deallocate_in(&&alloc);
        bare2.deallocate_in(&&alloc);
        str_path.deallocate_in(&&alloc);
        str_path2.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

//! Integration tests for `#[derive(CloneIn, DefaultIn, DeallocateIn)]`.

use ::core::alloc::Layout;
use ::core::alloc::{AllocError, Allocator};
use ::core::cell::{Cell, RefCell};
use ::core::marker::PhantomData;
use ::core::ptr::NonNull;
use ::std::alloc::Global;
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

/// Non-`Copy`, non-`Clone` handle forwarding to `CountingAllocator`.
struct NonCloneAlloc<'a>(&'a CountingAllocator);

// SAFETY: forwards every allocation and deallocation directly to `self.0`.
unsafe impl Allocator for NonCloneAlloc<'_> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        self.0.allocate(layout)
    }

    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        // SAFETY: `ptr` was handed out by `self.0`.
        unsafe { self.0.deallocate(ptr, layout) }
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

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct FreshTagged<'a, const N: usize> {
    tag: &'a str,
    marker: PhantomData<[u8; N]>,
}

#[allow(non_upper_case_globals)]
mod const_collision {
    use ::unmanaged::{CloneIn, DeallocateIn};

    #[derive(CloneIn, DeallocateIn)]
    pub struct ConstCollision<const __UnmanagedAlloc: usize> {
        pub data: [u8; __UnmanagedAlloc],
    }
}
use const_collision::ConstCollision;

#[test]
fn lifetime_and_const_generic_cases() {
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

    let mut fresh = FreshTagged::<8>::default_in(&alloc);
    fresh.tag = "fresh";
    let fresh_clone = fresh.clone_in(&alloc);
    assert_eq!(fresh_clone.tag, "fresh");
    // SAFETY: `FreshTagged` owns no heap buffers.
    unsafe {
        fresh.deallocate_in(&&alloc);
        fresh_clone.deallocate_in(&&alloc);
    }

    let buf = ConstCollision::<3> { data: [1, 2, 3] };
    let buf_clone = buf.clone_in(&alloc);
    assert_eq!(buf_clone.data, [1, 2, 3]);
    // SAFETY: `ConstCollision` owns no heap buffers.
    unsafe {
        buf.deallocate_in(&&alloc);
        buf_clone.deallocate_in(&&alloc);
    }
    alloc.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct HygieneFields<A: Allocator> {
    alloc: UnmanagedString<A>,
    r#type: UnmanagedString<A>,
    __unmanaged_alloc: UnmanagedString<A>,
    __unmanaged_field_0: UnmanagedString<A>,
}

#[test]
fn field_named_alloc_and_raw_identifier() {
    let alloc = CountingAllocator::new();
    let mut val = HygieneFields::<&CountingAllocator>::default_in(&alloc);
    push_str(&mut val.alloc, &alloc, "alloc-field");
    push_str(&mut val.r#type, &alloc, "raw-ident");
    push_str(&mut val.__unmanaged_alloc, &alloc, "synthetic-alloc-field");
    push_str(
        &mut val.__unmanaged_field_0,
        &alloc,
        "synthetic-binding-field",
    );
    let cloned = val.clone_in(&alloc);
    assert_eq!(&*cloned.alloc, "alloc-field");
    assert_eq!(&*cloned.r#type, "raw-ident");
    assert_eq!(&*cloned.__unmanaged_alloc, "synthetic-alloc-field");
    assert_eq!(&*cloned.__unmanaged_field_0, "synthetic-binding-field");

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
    #[default]
    Empty,
    Tuple(u32, UnmanagedString<A>),
    Named {
        label: UnmanagedString<A>,
        items: UnmanagedVec<u32, A>,
    },
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
enum TupleDefaultEnum<A: Allocator> {
    #[default]
    Pair(u32, UnmanagedString<A>),
    Other,
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
enum NamedDefaultEnum<A: Allocator> {
    #[default]
    Data {
        label: UnmanagedString<A>,
        count: u8,
    },
    Other,
}

#[derive(Default, CloneIn, DefaultIn, DeallocateIn, PartialEq, Eq, Debug)]
enum FieldlessMode {
    #[default]
    Fast,
    Slow,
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
    let td_clone = td.clone_in(&alloc_b);
    match &td_clone {
        TupleDefaultEnum::Pair(n, text) => {
            assert_eq!(*n, 8);
            assert_eq!(&**text, "td");
        }
        TupleDefaultEnum::Other => panic!("expected Pair variant"),
    }
    let td_other = TupleDefaultEnum::<&CountingAllocator>::Other;
    // SAFETY: each value is released with its owning allocator.
    unsafe {
        td.deallocate_in(&&alloc_a);
        td_clone.deallocate_in(&&alloc_b);
        td_other.deallocate_in(&&alloc_a);
    }

    let mut nd = NamedDefaultEnum::<&CountingAllocator>::default_in(&alloc_a);
    if let NamedDefaultEnum::Data { label, count } = &mut nd {
        push_str(label, &alloc_a, "nd");
        *count = 2;
    } else {
        panic!("expected Data variant");
    }
    let nd_clone = nd.clone_in(&alloc_b);
    match &nd_clone {
        NamedDefaultEnum::Data { label, count } => {
            assert_eq!(&**label, "nd");
            assert_eq!(*count, 2);
        }
        NamedDefaultEnum::Other => panic!("expected Data variant"),
    }
    let nd_other = NamedDefaultEnum::<&CountingAllocator>::Other;
    // SAFETY: each value is released with its owning allocator.
    unsafe {
        nd.deallocate_in(&&alloc_a);
        nd_clone.deallocate_in(&&alloc_b);
        nd_other.deallocate_in(&&alloc_a);
    }

    let mode = FieldlessMode::default_in(&alloc_a);
    assert_eq!(mode, FieldlessMode::default());
    let mode_clone = mode.clone_in(&alloc_b);
    assert_eq!(mode_clone, FieldlessMode::Fast);
    let slow = FieldlessMode::Slow;
    let slow_clone = slow.clone_in(&alloc_b);
    assert_eq!(slow_clone, FieldlessMode::Slow);
    // SAFETY: fieldless enum owns no heap buffers.
    unsafe {
        mode.deallocate_in(&&alloc_a);
        mode_clone.deallocate_in(&&alloc_b);
        slow.deallocate_in(&&alloc_a);
        slow_clone.deallocate_in(&&alloc_b);
    }

    fn assert_uninhabited_traits<
        T: CloneIn<Global> + DeallocateIn<Global> + DeallocateIn<CountingAllocator>,
    >() {
    }
    assert_uninhabited_traits::<Uninhabited>();

    alloc_a.assert_balanced();
    alloc_b.assert_balanced();
}

struct OrderTracker<'a> {
    id: u32,
    log: &'a RefCell<Vec<u32>>,
}

impl<A: Allocator> DeallocateIn<A> for OrderTracker<'_> {
    unsafe fn deallocate_in(self, _alloc: &A) {
        self.log.borrow_mut().push(self.id);
    }
}

#[derive(DeallocateIn)]
struct OrderedFields<'a> {
    first: OrderTracker<'a>,
    second: OrderTracker<'a>,
    third: OrderTracker<'a>,
}

#[test]
fn deallocate_in_releases_fields_in_declaration_order() {
    let log = RefCell::new(Vec::new());
    let value = OrderedFields {
        first: OrderTracker { id: 1, log: &log },
        second: OrderTracker { id: 2, log: &log },
        third: OrderTracker { id: 3, log: &log },
    };
    let alloc = CountingAllocator::new();
    // SAFETY: `OrderTracker::deallocate_in` only records release order.
    unsafe { value.deallocate_in(&alloc) };
    assert_eq!(&*log.borrow(), &[1, 2, 3]);
    alloc.assert_balanced();
}

#[derive(DeallocateIn)]
struct NonCloneAllocHolder<A: Allocator> {
    first: UnmanagedString<A>,
    second: UnmanagedString<A>,
}

#[test]
fn deallocate_in_does_not_require_clone_on_allocator() {
    let backing = CountingAllocator::new();
    let holder = NonCloneAllocHolder {
        first: UnmanagedString::from_string(String::from_str_in("one", NonCloneAlloc(&backing))),
        second: UnmanagedString::from_string(String::from_str_in("two", NonCloneAlloc(&backing))),
    };
    assert_eq!(backing.allocations.get(), 2);
    let alloc = NonCloneAlloc(&backing);
    // SAFETY: `alloc` forwards to the same `backing` allocator that created both strings.
    unsafe { holder.deallocate_in(&alloc) };
    backing.assert_balanced();
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct AllocAndClone<A: Allocator + Clone = Global> {
    name: UnmanagedString<A>,
    values: UnmanagedVec<u32, A>,
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct WhereAllocAndClone<A>
where
    A: Allocator + ::core::clone::Clone,
{
    name: UnmanagedString<A>,
    values: UnmanagedVec<u32, A>,
}

#[test]
fn existing_allocator_and_clone_bounds_round_trip() {
    let alloc_a = CountingAllocator::new();
    let alloc_b = CountingAllocator::new();

    let mut inline = AllocAndClone::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut inline.name, &alloc_a, "inline");
    // SAFETY: `&alloc_a` owns `inline.values`.
    unsafe { inline.values.with_alloc(&alloc_a) }.extend([1, 2]);
    let inline_copy = inline.clone_in(&alloc_b);
    assert_eq!(&*inline_copy.name, "inline");
    assert_eq!(&*inline_copy.values, &[1, 2]);
    // SAFETY: each value is released with its owning allocator.
    unsafe {
        inline.deallocate_in(&&alloc_a);
        inline_copy.deallocate_in(&&alloc_b);
    }

    let mut where_bound = WhereAllocAndClone::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut where_bound.name, &alloc_a, "where");
    // SAFETY: `&alloc_a` owns `where_bound.values`.
    unsafe { where_bound.values.with_alloc(&alloc_a) }.extend([3, 4]);
    let where_copy = where_bound.clone_in(&alloc_b);
    assert_eq!(&*where_copy.name, "where");
    assert_eq!(&*where_copy.values, &[3, 4]);
    // SAFETY: each value is released with its owning allocator.
    unsafe {
        where_bound.deallocate_in(&&alloc_a);
        where_copy.deallocate_in(&&alloc_b);
    }

    alloc_a.assert_balanced();
    alloc_b.assert_balanced();
}

mod my_clone {
    pub trait Clone {}
    impl<T> Clone for T {}
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct CustomCloneBound<A: Allocator + my_clone::Clone> {
    name: UnmanagedString<A>,
    values: UnmanagedVec<u32, A>,
}

#[test]
fn non_std_clone_bound_still_gets_core_clone_bound() {
    let alloc_a = CountingAllocator::new();
    let alloc_b = CountingAllocator::new();
    let mut value = CustomCloneBound::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut value.name, &alloc_a, "custom-clone");
    // SAFETY: `&alloc_a` owns `value.values`.
    unsafe { value.values.with_alloc(&alloc_a) }.extend([10, 20]);
    let copy = value.clone_in(&alloc_b);
    assert_eq!(&*copy.name, "custom-clone");
    assert_eq!(&*copy.values, &[10, 20]);
    // SAFETY: each value is released with its owning allocator.
    unsafe {
        value.deallocate_in(&&alloc_a);
        copy.deallocate_in(&&alloc_b);
    }
    alloc_a.assert_balanced();
    alloc_b.assert_balanced();
}

mod rt_reexport {
    #[doc(hidden)]
    pub use ::unmanaged as __unmanaged;
    pub use ::unmanaged::{CloneIn, DeallocateIn, DefaultIn};
}

#[derive(rt_reexport::CloneIn, rt_reexport::DefaultIn, rt_reexport::DeallocateIn)]
#[unmanaged(crate = rt_reexport::__unmanaged)]
struct ReexportedRecord<A: Allocator> {
    label: UnmanagedString<A>,
    count: u32,
}

#[derive(rt_reexport::CloneIn, rt_reexport::DefaultIn, rt_reexport::DeallocateIn)]
#[unmanaged(crate = rt_reexport::__unmanaged)]
enum ReexportedEnum<A: Allocator> {
    #[default]
    Empty,
    Text(UnmanagedString<A>),
}

#[derive(rt_reexport::CloneIn, rt_reexport::DefaultIn, rt_reexport::DeallocateIn)]
#[unmanaged(crate = rt_reexport::__unmanaged)]
struct ReexportedFresh<T> {
    item: T,
}

#[derive(rt_reexport::CloneIn, rt_reexport::DefaultIn, rt_reexport::DeallocateIn)]
#[unmanaged(crate = crate::rt_reexport::__unmanaged)]
struct CratePathRecord<A: Allocator> {
    label: UnmanagedString<A>,
}

#[derive(rt_reexport::CloneIn, rt_reexport::DefaultIn, rt_reexport::DeallocateIn)]
#[unmanaged(crate = self::rt_reexport::__unmanaged)]
struct SelfPathRecord<A: Allocator> {
    label: UnmanagedString<A>,
}

#[derive(CloneIn, DefaultIn, DeallocateIn)]
#[unmanaged(crate = ::unmanaged)]
struct AbsPathRecord<A: Allocator> {
    label: UnmanagedString<A>,
}

mod nested_reexport {
    use ::core::alloc::Allocator;
    use ::unmanaged::UnmanagedString;

    #[derive(
        super::rt_reexport::CloneIn, super::rt_reexport::DefaultIn, super::rt_reexport::DeallocateIn,
    )]
    #[unmanaged(crate = super::rt_reexport::__unmanaged)]
    pub struct SuperPathRecord<A: Allocator> {
        pub label: UnmanagedString<A>,
    }
}

macro_rules! define_reexported_record {
    ($name:ident) => {
        #[derive(
            $crate::rt_reexport::CloneIn,
            $crate::rt_reexport::DefaultIn,
            $crate::rt_reexport::DeallocateIn,
        )]
        #[unmanaged(crate = $crate::rt_reexport::__unmanaged)]
        struct $name<A: Allocator> {
            label: UnmanagedString<A>,
        }
    };
}

define_reexported_record!(MacroCratePathRecord);

#[test]
fn crate_path_override_works_through_reexport() {
    let alloc_a = CountingAllocator::new();
    let alloc_b = CountingAllocator::new();

    let mut rec = ReexportedRecord::<&CountingAllocator>::default_in(&alloc_a);
    rec.count = 7;
    push_str(&mut rec.label, &alloc_a, "reexported");
    let rec_copy = rec.clone_in(&alloc_b);
    assert_eq!(rec_copy.count, 7);
    assert_eq!(&*rec_copy.label, "reexported");
    // SAFETY: each record is released with its owning allocator.
    unsafe {
        rec.deallocate_in(&&alloc_a);
        rec_copy.deallocate_in(&&alloc_b);
    }

    let empty = ReexportedEnum::<&CountingAllocator>::default_in(&alloc_a);
    assert!(matches!(empty, ReexportedEnum::Empty));
    let mut text = UnmanagedString::default_in(&alloc_a);
    push_str(&mut text, &alloc_a, "variant");
    let filled = ReexportedEnum::Text(text);
    let filled_copy = filled.clone_in(&alloc_b);
    match &filled_copy {
        ReexportedEnum::Text(s) => assert_eq!(&**s, "variant"),
        ReexportedEnum::Empty => panic!("expected Text variant"),
    }
    // SAFETY: each enum is released with its owning allocator.
    unsafe {
        empty.deallocate_in(&&alloc_a);
        filled.deallocate_in(&&alloc_a);
        filled_copy.deallocate_in(&&alloc_b);
    }

    let mut fresh = ReexportedFresh::<UnmanagedString<&CountingAllocator>>::default_in(&alloc_a);
    push_str(&mut fresh.item, &alloc_a, "fresh");
    let fresh_copy = fresh.clone_in(&alloc_b);
    assert_eq!(&*fresh_copy.item, "fresh");
    // SAFETY: each wrapper is released with its owning allocator.
    unsafe {
        fresh.deallocate_in(&&alloc_a);
        fresh_copy.deallocate_in(&&alloc_b);
    }

    let mut crate_rec = CratePathRecord::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut crate_rec.label, &alloc_a, "crate");
    let crate_copy = crate_rec.clone_in(&alloc_b);
    assert_eq!(&*crate_copy.label, "crate");
    // SAFETY: each record is released with its owning allocator.
    unsafe {
        crate_rec.deallocate_in(&&alloc_a);
        crate_copy.deallocate_in(&&alloc_b);
    }

    let mut self_rec = SelfPathRecord::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut self_rec.label, &alloc_a, "self");
    let self_copy = self_rec.clone_in(&alloc_b);
    assert_eq!(&*self_copy.label, "self");
    // SAFETY: each record is released with its owning allocator.
    unsafe {
        self_rec.deallocate_in(&&alloc_a);
        self_copy.deallocate_in(&&alloc_b);
    }

    let mut abs_rec = AbsPathRecord::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut abs_rec.label, &alloc_a, "abs");
    let abs_copy = abs_rec.clone_in(&alloc_b);
    assert_eq!(&*abs_copy.label, "abs");
    // SAFETY: each record is released with its owning allocator.
    unsafe {
        abs_rec.deallocate_in(&&alloc_a);
        abs_copy.deallocate_in(&&alloc_b);
    }

    let mut super_rec =
        nested_reexport::SuperPathRecord::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut super_rec.label, &alloc_a, "super");
    let super_copy = super_rec.clone_in(&alloc_b);
    assert_eq!(&*super_copy.label, "super");
    // SAFETY: each record is released with its owning allocator.
    unsafe {
        super_rec.deallocate_in(&&alloc_a);
        super_copy.deallocate_in(&&alloc_b);
    }

    let mut macro_rec = MacroCratePathRecord::<&CountingAllocator>::default_in(&alloc_a);
    push_str(&mut macro_rec.label, &alloc_a, "macro");
    let macro_copy = macro_rec.clone_in(&alloc_b);
    assert_eq!(&*macro_copy.label, "macro");
    // SAFETY: each record is released with its owning allocator.
    unsafe {
        macro_rec.deallocate_in(&&alloc_a);
        macro_copy.deallocate_in(&&alloc_b);
    }

    alloc_a.assert_balanced();
    alloc_b.assert_balanced();
}

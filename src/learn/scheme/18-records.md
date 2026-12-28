---
title: Records
level: advanced
reading: TSPL4, chapter 9
---
A **record type** is a new kind of data with named fields. A list or a vector
can hold the same values, but a record is better in two ways. It has its own
predicate, so code can tell it apart from every other kind of value. And its
accessors check their argument, so a mistake shows at once, and not three
calls later.

### Defining a record type

`define-record-type` takes a name and a list of fields. It defines a
constructor, `make-` and the name, a predicate, the name and `?`, and an
accessor for each field, the name, `-` and the field.

```scheme
(define-record-type planet (fields name moons))
(define earth (make-planet "Earth" 1))
(list (planet? earth) (planet-name earth) (planet-moons earth) (planet? 'mars))
```

The constructor takes one argument for each field, in order. Each call makes
a new record. `(planet-name 'mars)` raises an exception, because `'mars` is
not a planet.

### Mutable fields

Fields are immutable unless you say otherwise. Write `(mutable field)` to get
a mutator too, named after the accessor with `-set!` at the end.

```scheme
(define-record-type page-counter (fields label (mutable hits)))
(define home (make-page-counter 'home 0))
(page-counter-hits-set! home (+ (page-counter-hits home) 1))
(page-counter-hits home)
```

Make a field mutable only when the program needs to change it. Immutable
records are easier to reason about, because no other code can change them
behind your back.

### Choosing the names

If the default names do not suit you, give them yourself. In place of the
type's name, write a list of the name, the constructor and the predicate. A
field can be written `(immutable field accessor)` or
`(mutable field accessor mutator)`.

```scheme
(define-record-type (reading new-reading reading?)
  (fields (immutable degrees reading-degrees)
          (mutable note reading-note set-reading-note!)))
(define r (new-reading 21 "morning"))
(set-reading-note! r "noon")
(list (reading? r) (reading-degrees r) (reading-note r))
```

### A parent type

A record type can extend another with `(parent type)`. The new type has the
parent's fields first, then its own. Its records satisfy the parent's
predicate, and the parent's accessors work on them.

```scheme
(define-record-type ringed-planet (parent planet) (fields rings))
(define saturn (make-ringed-planet "Saturn" 146 7))
(list (planet? saturn) (planet-name saturn) (ringed-planet-rings saturn))
```

### A queue built from records

A queue gives its elements back in the order they came in. With a list, you
can add at the front in one step, but adding at the end means walking the
whole list. Records with mutable fields fix that. Each element sits in a
**node** that points to the next node. The queue points to its first node
and to its last, so both ends are one step away. `#f` means "no node".

```given
(define-record-type qnode (fields item (mutable next)))

(define-record-type fifo-queue (fields (mutable front) (mutable back)))

(define (new-fifo-queue) (make-fifo-queue #f #f))

(define (fifo-queue-empty? q) (not (fifo-queue-front q)))

(define (fifo-queue->list q)
  (let loop ([node (fifo-queue-front q)])
    (if node
        (cons (qnode-item node) (loop (qnode-next node)))
        '())))
```

A new queue has no nodes. The exercises below add `fifo-queue-push!` and
`fifo-queue-pop!`.

```scheme
(let ([q (new-fifo-queue)])
  (list (fifo-queue-empty? q) (fifo-queue->list q)))
```

## Exercise: A record of your own

Define a record type `garden-bed` with two fields, `length` and `width`.
Then define `(garden-bed-area bed)`, the length times the width. The stub
has a placeholder for the constructor too: replace both with your
`define-record-type` and your procedure.

```stub
(define (garden-bed-area bed)
  (not-written-yet 'garden-bed-area))

(define (make-garden-bed length width)
  (not-written-yet 'make-garden-bed))
```

```hint
`(define-record-type garden-bed (fields length width))` defines
`make-garden-bed`, `garden-bed?`, `garden-bed-length` and
`garden-bed-width`.
```

```solution
(define-record-type garden-bed (fields length width))

(define (garden-bed-area bed)
  (* (garden-bed-length bed) (garden-bed-width bed)))
```

```check
(is (= 6 (garden-bed-area (make-garden-bed 2 3))))
(is (garden-bed? (make-garden-bed 1 1)))
(is (= 4 (garden-bed-length (make-garden-bed 4 5))))
(is (= 5 (garden-bed-width (make-garden-bed 4 5))))
(is-false (garden-bed? (vector 2 3)))
```

## Exercise: Add to the queue

Define `(fifo-queue-push! q x)`, which adds `x` at the back of the queue `q`.
Make a new node for `x`. If the queue has a back node, link that node to the
new one. If the queue is empty, the new node is also the front. Either way,
the new node is the new back.

```stub
(define (fifo-queue-push! q x)
  (not-written-yet 'fifo-queue-push!))
```

```hint
`(make-qnode x #f)` makes the node. Use `qnode-next-set!`,
`fifo-queue-front-set!` and `fifo-queue-back-set!`.
```

```solution
(define (fifo-queue-push! q x)
  (let ([node (make-qnode x #f)])
    (if (fifo-queue-back q)
        (qnode-next-set! (fifo-queue-back q) node)
        (fifo-queue-front-set! q node))
    (fifo-queue-back-set! q node)))
```

```check
(is (equal? '(1 2 3) (let ([q (new-fifo-queue)]) (fifo-queue-push! q 1) (fifo-queue-push! q 2) (fifo-queue-push! q 3) (fifo-queue->list q))))
(is (equal? '(only) (let ([q (new-fifo-queue)]) (fifo-queue-push! q 'only) (fifo-queue->list q))))
(is (eq? 'z (let ([q (new-fifo-queue)]) (fifo-queue-push! q 'y) (fifo-queue-push! q 'z) (qnode-item (fifo-queue-back q)))))
(is (eq? 'y (let ([q (new-fifo-queue)]) (fifo-queue-push! q 'y) (fifo-queue-push! q 'z) (qnode-item (fifo-queue-front q)))))
```

## Exercise: Take from the queue

This `fifo-queue-pop!` removes the front element and returns it, and raises
an error when the queue is empty. It works until the queue becomes empty.
After that, the next element you push is lost. Find the field it forgets to
update, and fix it.

```fix
(define (fifo-queue-pop! q)
  (let ([node (fifo-queue-front q)])
    (unless node (error 'fifo-queue-pop! "the queue is empty"))
    (fifo-queue-front-set! q (qnode-next node))
    (qnode-item node)))
```

```hint
After the last node is taken, the front is `#f`, but the back still points
to the old node. `fifo-queue-push!` then links the new node to that old one.
When the front becomes `#f`, set the back to `#f` too.
```

```solution
(define (fifo-queue-pop! q)
  (let ([node (fifo-queue-front q)])
    (unless node (error 'fifo-queue-pop! "the queue is empty"))
    (fifo-queue-front-set! q (qnode-next node))
    (unless (fifo-queue-front q) (fifo-queue-back-set! q #f))
    (qnode-item node)))
```

```check
(is (equal? '(1 2) (let ([q (new-fifo-queue)]) (fifo-queue-push! q 1) (fifo-queue-push! q 2) (let* ([a (fifo-queue-pop! q)] [b (fifo-queue-pop! q)]) (list a b)))))
(is (eq? 'b (let ([q (new-fifo-queue)]) (fifo-queue-push! q 'a) (fifo-queue-pop! q) (fifo-queue-push! q 'b) (fifo-queue-pop! q))))
(is-false (fifo-queue-back (let ([q (new-fifo-queue)]) (fifo-queue-push! q 'a) (fifo-queue-pop! q) q)))
(signals (fifo-queue-pop! (new-fifo-queue)))
```

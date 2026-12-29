---
title: Assignment and state
level: beginner
reading: TSPL4, section 2.9
---
Until now a name kept the value it was bound to. `set!` changes it. With
`set!`, a procedure can remember things from one call to the next. That
power has a cost: the answer of a call can then depend on what ran before
it. This lesson shows how to use state, and where it needs care.

### set!

`(set! name expr)` evaluates `expr` and stores its value in the variable
`name`, which must exist already. It does not make a new variable, as
`define` and `let` do.

```scheme
(define visits 0)
(set! visits (+ visits 1))
(set! visits (+ visits 1))
visits
```

The value of a `set!` expression itself is unspecified. Do not use it.

### A body with several expressions

The body of a `lambda` or a `let` can hold more than one expression. Scheme
evaluates them in order and returns the value of the last one. The earlier
ones are there for what they do, such as a `set!`.

```scheme
(define (visit!)
  (set! visits (+ visits 1))
  visits)
(visit!)
```

A name that ends in `!` says that the procedure changes something.
`begin` groups expressions in the same way where only one is allowed, as in
the branches of an `if`.

```scheme
(if (> visits 0)
    (begin (set! visits 0) 'reset)
    'already-zero)
```

### State that belongs to a procedure

`visits` is a top-level name, so any code can change it. To keep a count
private, bind it with `let` and return a `lambda` from inside the `let`. The
`lambda` can read and change the variable, and nothing else can see it.

```scheme
(define next-ticket
  (let ([last 0])
    (lambda ()
      (set! last (+ last 1))
      last)))
(next-ticket)
(next-ticket)
```

The second call returns 2. The variable `last` lives on between calls,
because the procedure still uses it.

### A new state for each object

Put the `let` inside a procedure, and each call makes a new variable. Each
procedure it returns has a state of its own.

```scheme
(define (make-score)
  (let ([points 0])
    (lambda (n)
      (set! points (+ points n))
      points)))
(define red (make-score))
(define blue (make-score))
(red 5)
(red 3)
(blue 1)
```

`(red 3)` returns 8, and `(blue 1)` returns 1. The two scores do not share
`points`.

### Objects that take messages

A procedure with state can act as an object. Its first argument is a
**message**, a symbol that names what to do. The rest are the message's
arguments. `cond` and `eq?` choose the action.

```scheme
(define (make-lamp)
  (let ([on? #f] [switches 0])
    (lambda (message . args)
      (cond [(eq? message 'toggle)
             (set! on? (not on?))
             (set! switches (+ switches 1))
             on?]
            [(eq? message 'on?) on?]
            [(eq? message 'switches) switches]
            [else (error 'make-lamp "unknown message" message)]))))
(define desk (make-lamp))
(desk 'toggle)
(desk 'toggle)
(list (desk 'on?) (desk 'switches))
```

A `cond` clause can hold several expressions after its test, as a body can.
`(error who message irritant ...)` raises an exception: `who` names the
procedure, and the message and the other values say what went wrong.

### Why state needs care

Scheme does not fix the order in which it evaluates the arguments of a call.
Chez may pick any order, and the order can differ from one piece of code to
the next. When the arguments change state, the order changes the answer.

```scheme
(define counter-for-order (make-score))
(list (counter-for-order 1) (counter-for-order 10))
```

That list can be `(1 11)` or `(11 10)`. To make the order sure, bind the
results one at a time. `let*` is like `let`, but it evaluates its bindings
in order, and each one can use the names before it.

```scheme
(define steady (make-score))
(let* ([first (steady 1)] [second (steady 10)])
  (list first second))
```

This gives `(1 11)` every time. Two other rules help. Give an object one
name where you can, since a change made through one name shows through
every other name for it. And keep state inside the procedure that owns it,
so only its messages can change it.

## Exercise: A ticker

Define `(make-ticker step)`. It returns a procedure of no arguments. Its
first call returns `step`, the next call `2 * step`, and so on. Each ticker
has its own count.

```stub
(define (make-ticker step)
  (not-written-yet 'make-ticker))
```

```hint
Use the shape of `make-score`: a `let` with a variable that starts at 0,
and a `lambda` that adds `step` to it with `set!`, then returns it.
```

```solution
(define (make-ticker step)
  (let ([total 0])
    (lambda ()
      (set! total (+ total step))
      total)))
```

```check
(is (equal? '(5 10 15) (let* ([t (make-ticker 5)] [a (t)] [b (t)] [c (t)]) (list a b c))))
(is (equal? '(1 2 1) (let* ([t (make-ticker 1)] [u (make-ticker 1)] [a (t)] [b (t)] [c (u)]) (list a b c))))
(is (= -2 (let ([t (make-ticker -2)]) (t))))
```

## Exercise: A queue object

Define `(make-message-queue)`. It returns an object that takes these
messages. A queue gives back its items in the order they went in.

- `(q 'put x)` adds `x` at the back.
- `(q 'take)` removes the item at the front and returns it. On an empty
  queue it raises an exception with `error`.
- `(q 'size)` returns the number of items.
- `(q 'empty?)` returns `#t` or `#f`.

Keep the items in a list, front first. `append` and `length` are fine to
use here.

```stub
(define (make-message-queue)
  (not-written-yet 'make-message-queue))
```

```hint
`'put` sets the list to `(append items (list x))`. `'take` saves
`(car items)` in a `let`, sets the list to its `cdr`, and returns the saved
item. The argument of `'put` is `(car args)`.
```

```solution
(define (make-message-queue)
  (let ([items '()])
    (lambda (message . args)
      (cond [(eq? message 'put)
             (set! items (append items (list (car args))))]
            [(eq? message 'take)
             (if (null? items)
                 (error 'make-message-queue "the queue is empty")
                 (let ([front (car items)])
                   (set! items (cdr items))
                   front))]
            [(eq? message 'size) (length items)]
            [(eq? message 'empty?) (null? items)]
            [else (error 'make-message-queue "unknown message" message)]))))
```

```check
(is (equal? '(a b c) (let ([q (make-message-queue)]) (q 'put 'a) (q 'put 'b) (q 'put 'c) (let* ([x (q 'take)] [y (q 'take)] [z (q 'take)]) (list x y z)))))
(is (eq? #t (let ([q (make-message-queue)]) (q 'empty?))))
(is (equal? '(2 #f) (let ([q (make-message-queue)]) (q 'put 1) (q 'put 2) (list (q 'size) (q 'empty?)))))
(is (equal? '(1 2) (let ([q (make-message-queue)]) (q 'put 1) (let* ([x (q 'take)]) (q 'put 2) (list x (q 'take))))))
(signals (let ([q (make-message-queue)]) (q 'take)))
(is (= 0 (let ([q (make-message-queue)] [r (make-message-queue)]) (q 'put 'x) (r 'size))))
```

## Exercise: Only once

Define `(run-only-once thunk)`. `thunk` is a procedure of no arguments. It
returns a new procedure of no arguments. The first call to the new procedure
calls `thunk` and returns its value. Every later call returns that same
value without calling `thunk` again. This must work when `thunk` returns
`#f`, too.

```stub
(define (run-only-once thunk)
  (not-written-yet 'run-only-once))
```

```hint
Keep two variables: one that says whether `thunk` has run, and one that
holds its value. Do not use the value as the flag, since the value can be
`#f`.
```

```solution
(define (run-only-once thunk)
  (let ([done? #f] [saved #f])
    (lambda ()
      (if done?
          saved
          (begin
            (set! saved (thunk))
            (set! done? #t)
            saved)))))
```

```check
(is (equal? '(1 1 1) (let* ([n 0] [f (run-only-once (lambda () (set! n (+ n 1)) n))] [a (f)] [b (f)] [c (f)]) (list a b c))))
(is (= 1 (let* ([n 0] [f (run-only-once (lambda () (set! n (+ n 1)) n))]) (f) (f) (f) n)))
(is (= 1 (let* ([n 0] [f (run-only-once (lambda () (set! n (+ n 1)) #f))]) (f) (f) n)))
(is (eq? 'hello (let ([f (run-only-once (lambda () 'hello))]) (f) (f))))
```

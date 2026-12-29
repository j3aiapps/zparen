---
title: Continuations
level: advanced
reading: TSPL4, sections 3.3 and 5.6
---
At each step of a computation, something waits for the value of the current
expression. That waiting work is the expression's **continuation**: the rest
of the computation. Scheme lets you capture a continuation as a procedure and
call it later. With that one tool you can write early exits, generators and
other kinds of control.

### The rest of the computation

In `(+ 1 (* 2 3))`, when Scheme evaluates `(* 2 3)`, its continuation is "add
1 to the value, and return that". Every expression has a continuation like
this, even if you never see it.

### call/cc

`call/cc`, short for `call-with-current-continuation`, takes a procedure of
one argument. It calls that procedure with the current continuation, as a
procedure `k`. If the procedure returns normally, its value goes to the
continuation as usual:

```scheme
(+ 1 (call/cc (lambda (k) 10)))
```

If it calls `k` with a value, that value goes to the continuation at once,
and the work that was waiting inside the procedure is dropped. Here the
multiplication never happens:

```scheme
(+ 1 (call/cc (lambda (k) (* 100 (k 10)))))
```

### Early exit

A common use is to leave a loop early. `for-each` has no way to stop, but a
continuation captured outside it can jump out:

```scheme
(define (first-even lst)
  (call/cc
   (lambda (return)
     (for-each (lambda (x) (when (even? x) (return x))) lst)
     #f)))
(list (first-even '(1 3 4 5 6)) (first-even '(1 3)))
```

### Continuations are values

A continuation is an ordinary value. You can keep it in a variable and call
it after `call/cc` has returned. Then the computation goes back to that point
and runs from there again. Here the rest of the `let` body runs three times:

```scheme
(let ([again #f] [n 0])
  (call/cc (lambda (k) (set! again k)))
  (set! n (+ n 1))
  (if (< n 3) (again 'go) n))
```

The variable `n` is not bound again. Its value carries over from one run to
the next, so the loop stops.

### A generator

Two continuations can pass control back and forth. A **generator** is a
procedure that gives the next value of some walk each time you call it. This
one walks a list with `for-each`. At each element it saves where it is, in
`resume`, then jumps back to its caller with the element. The next call
jumps back into the walk.

```scheme
(define (make-list-stepper lst)
  (define return #f)
  (define (resume)
    (for-each (lambda (x)
                (call/cc (lambda (here)
                           (set! resume (lambda () (here #f)))
                           (return x))))
              lst)
    (return 'done))
  (lambda ()
    (call/cc (lambda (caller)
               (set! return caller)
               (resume)))))
(define step (make-list-stepper '(a b c)))
(let* ([x (step)] [y (step)] [z (step)] [w (step)])
  (list x y z w))
```

Each call stores its own caller in `return`, so the walk always gives its
value to the newest call. After the last element the walk ends and returns
`done`, and it does again on every later call.

### dynamic-wind

Jumps make cleanup harder: code after a call may never run. `dynamic-wind`
takes three procedures of no arguments, `before`, `thunk` and `after`. It
calls `before`, then `thunk`, then `after`, and returns the value of `thunk`.
`after` also runs when a continuation jumps out of `thunk`, and `before` runs
again when one jumps back in.

```scheme
(let ([log '()])
  (call/cc
   (lambda (k)
     (dynamic-wind
      (lambda () (set! log (cons 'in log)))
      (lambda () (k 'escaped) (set! log (cons 'not-reached log)))
      (lambda () (set! log (cons 'out log))))))
  (reverse log))
```

An exception that leaves `thunk` runs `after` too, so `dynamic-wind` is the
right place to close a file or undo a change.

## Exercise: Stop at zero

Define `(product-or-zero lst)`, which multiplies the numbers in `lst`. Use
`for-each` and `call/cc`. When it meets a 0, it returns 0 at once, and does
not look at the elements after it, which may not be numbers. The product of
the empty list is 1.

```stub
(define (product-or-zero lst)
  (not-written-yet 'product-or-zero))
```

```hint
Keep a running product in a variable and update it with `set!` inside the
`for-each`. Capture `return` with `call/cc` around the loop, and call
`(return 0)` when an element is zero.
```

```solution
(define (product-or-zero lst)
  (call/cc
   (lambda (return)
     (let ([product 1])
       (for-each (lambda (x)
                   (when (zero? x) (return 0))
                   (set! product (* product x)))
                 lst)
       product))))
```

```check
(is (= 24 (product-or-zero '(1 2 3 4))))
(is (= 1 (product-or-zero '())))
(is (= 0 (product-or-zero '(5 0 x y))))
(is (= 0 (product-or-zero (list 0 "not a number"))))
(is (= -6 (product-or-zero '(-1 2 3))))
```

## Exercise: Leaves on demand

Define `(make-leaf-generator tree)`. `tree` is a list whose elements may be
lists in turn. It returns a generator: a procedure of no arguments that gives
the next leaf of `tree`, from left to right, each time you call it. A leaf is
anything that is neither a pair nor the empty list. After the last leaf it
gives `done`, and keeps giving `done`.

```stub
(define (make-leaf-generator tree)
  (not-written-yet 'make-leaf-generator))
```

```hint
Follow `make-list-stepper`, but walk the tree with a recursive procedure in
place of `for-each`: walk the `car`, then the `cdr`. At a leaf, save the
continuation in `resume` and jump to `return` with the leaf.
```

```solution
(define (make-leaf-generator tree)
  (define return #f)
  (define (walk t)
    (cond [(null? t) 'nothing]
          [(pair? t) (walk (car t)) (walk (cdr t))]
          [else (call/cc (lambda (here)
                           (set! resume (lambda () (here #f)))
                           (return t)))]))
  (define (resume)
    (walk tree)
    (return 'done))
  (lambda ()
    (call/cc (lambda (caller)
               (set! return caller)
               (resume)))))
```

```check
(is (equal? '(a b c d e done done)
            (let ([g (make-leaf-generator '((a b) (c (d)) e))])
              (let loop ([n 7] [acc '()])
                (if (= n 0) (reverse acc) (let ([v (g)]) (loop (- n 1) (cons v acc))))))))
(is (eq? 'done ((make-leaf-generator '()))))
(is (eq? 'x ((make-leaf-generator '(() ((x)))))))
(is (equal? '(1 a 2 b)
            (let* ([g1 (make-leaf-generator '(1 (2)))]
                   [g2 (make-leaf-generator '((a) b))]
                   [v1 (g1)] [v2 (g2)] [v3 (g1)] [v4 (g2)])
              (list v1 v2 v3 v4))))
```

## Exercise: A value for a while

Chez has **boxes**: `(box x)` makes a box that holds `x`, `(unbox b)` gives
what it holds, and `(set-box! b y)` puts `y` in it.

Define `(with-box-set b v thunk)`. It puts `v` in the box `b`, calls `thunk`,
then puts the old value back, and returns the value of `thunk`. The old value
must come back however control leaves `thunk`, also by a jump. If a
continuation jumps back into `thunk`, `b` must hold `v` again.

```stub
(define (with-box-set b v thunk)
  (not-written-yet 'with-box-set))
```

```hint
Use `dynamic-wind`. Its `before` saves the current value of the box in a
local variable and puts `v` in. Its `after` puts the saved value back.
```

```solution
(define (with-box-set b v thunk)
  (let ([saved #f])
    (dynamic-wind
     (lambda () (set! saved (unbox b)) (set-box! b v))
     thunk
     (lambda () (set-box! b saved)))))
```

```check
(is (equal? '(inside outside)
            (let* ([b (box 'outside)]
                   [seen (with-box-set b 'inside (lambda () (unbox b)))])
              (list seen (unbox b)))))
(is (equal? '(left outside)
            (let* ([b (box 'outside)]
                   [v (call/cc (lambda (k) (with-box-set b 'inside (lambda () (k 'left)))))])
              (list v (unbox b)))))
(is (equal? '(1 0 1 0)
            (let ([b (box 0)] [back-in #f] [trace '()])
              (with-box-set b 1 (lambda ()
                                  (call/cc (lambda (k) (set! back-in k)))
                                  (set! trace (cons (unbox b) trace))))
              (set! trace (cons (unbox b) trace))
              (when (< (length trace) 4) (back-in #f))
              (reverse trace))))
```

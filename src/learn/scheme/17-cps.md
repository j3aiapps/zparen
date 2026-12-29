---
title: Continuation passing style
level: advanced
reading: TSPL4, section 3.4
---
In the last lesson, continuations were hidden until `call/cc` caught one. In
**continuation passing style**, or CPS, you pass them by hand. Each procedure
takes one more argument, a procedure `k`. It does not return its result. It
calls `k` with it. Then every step of the control is in plain sight, in your
code.

### Direct style and CPS

Here is a procedure in the usual, direct style, and the same procedure in
CPS. By custom, the name of a CPS procedure ends in `-k` or `/k`.

```scheme
(define (square x) (* x x))
(define (square-k x k) (k (* x x)))
(list (square 5) (square-k 5 (lambda (v) v)))
```

To get the plain value out, pass the identity procedure, `(lambda (v) v)`, as
the last continuation.

### Recursion in CPS

In the direct style, `length` must add 1 after the recursive call returns.
That pending work waits on the stack. In CPS, the pending work goes into a
new continuation, and the recursive call is a tail call:

```scheme
(define (length-k lst k)
  (if (null? lst)
      (k 0)
      (length-k (cdr lst) (lambda (n) (k (+ n 1))))))
(length-k '(a b c) (lambda (n) n))
```

Read the new continuation as "when you have the length of the rest, add 1
and give that to `k`". Each call makes the chain of waiting work one longer,
as the stack would.

### Order made explicit

In `(+ (f x) (g y))`, Scheme does not say which call comes first. In CPS you
choose, because each step names the step after it. This computes 2 times 3,
plus 4, and every value between the steps has a name:

```scheme
(define (add-k a b k) (k (+ a b)))
(define (mul-k a b k) (k (* a b)))
(mul-k 2 3 (lambda (p) (add-k p 4 (lambda (s) s))))
```

### More than one result

A continuation can take more than one argument. So a CPS procedure can give
back two results without building a list or a pair for them:

```scheme
(define (split-evens-k lst k)
  (if (null? lst)
      (k '() '())
      (split-evens-k (cdr lst)
                     (lambda (evens odds)
                       (if (even? (car lst))
                           (k (cons (car lst) evens) odds)
                           (k evens (cons (car lst) odds)))))))
(split-evens-k '(1 2 3 4 5) list)
```

### Success and failure

A procedure can take two continuations: one to call when it succeeds, and
one to call when it fails. This keeps "found the value `#f`" apart from
"found nothing", which a single return value cannot do.

```scheme
(define (find-k pred lst succeed fail)
  (cond [(null? lst) (fail)]
        [(pred (car lst)) (succeed (car lst))]
        [else (find-k pred (cdr lst) succeed fail)]))
(list (find-k not '(1 #f 2) (lambda (x) (list 'found x)) (lambda () 'none))
      (find-k even? '(1 3) (lambda (x) (list 'found x)) (lambda () 'none)))
```

### Early exit without call/cc

In CPS, leaving early needs no special tool. Call the outer continuation and
drop the chain of pending work. This product stops at the first 0 and does
none of the waiting multiplications:

```scheme
(define (product-k lst k)
  (let loop ([lst lst] [then k])
    (cond [(null? lst) (then 1)]
          [(zero? (car lst)) (k 0)]
          [else (loop (cdr lst) (lambda (p) (then (* (car lst) p))))])))
(list (product-k '(1 2 3 4) (lambda (v) v)) (product-k '(1 2 0 x) (lambda (v) v)))
```

That is why CPS makes control explicit: a jump is just a call to a different
continuation. Compilers often turn programs into CPS for the same reason.

## Exercise: Sum in CPS

Define `(sum-list/k lst k)`, which adds the numbers in `lst` and calls `k`
with the sum. Write it in CPS, as `length-k` is: recursive, with the pending
addition in a new continuation. It calls `k` exactly once.

```stub
(define (sum-list/k lst k)
  (not-written-yet 'sum-list/k))
```

```hint
For the empty list, call `(k 0)`. Otherwise recur on the `cdr` with a
continuation that takes the sum of the rest, adds the `car`, and gives the
total to `k`.
```

```solution
(define (sum-list/k lst k)
  (if (null? lst)
      (k 0)
      (sum-list/k (cdr lst) (lambda (s) (k (+ (car lst) s))))))
```

```check
(is (= 6 (sum-list/k '(1 2 3) (lambda (v) v))))
(is (equal? '(0) (sum-list/k '() list)))
(is (equal? '(sum 10) (sum-list/k '(1 2 3 4) (lambda (v) (list 'sum v)))))
(is (= 1 (let ([calls 0]) (sum-list/k '(5 6) (lambda (v) (set! calls (+ calls 1)) v)) calls)))
```

## Exercise: Count leaves in CPS

Define `(leaf-count/k tree k)`. `tree` is a list whose elements may be lists
in turn. It counts the leaves, the values that are neither pairs nor the
empty list, and calls `k` with the count. A tree that is a single leaf has a
count of 1. Write it in CPS: both recursive calls, on the `car` and on the
`cdr`, take a continuation.

```stub
(define (leaf-count/k tree k)
  (not-written-yet 'leaf-count/k))
```

```hint
For a pair, count the `car` with a continuation that receives `a`. Inside
it, count the `cdr` with a continuation that receives `d` and calls
`(k (+ a d))`.
```

```solution
(define (leaf-count/k tree k)
  (cond [(null? tree) (k 0)]
        [(pair? tree)
         (leaf-count/k (car tree)
                       (lambda (a)
                         (leaf-count/k (cdr tree)
                                       (lambda (d) (k (+ a d))))))]
        [else (k 1)]))
```

```check
(is (= 4 (leaf-count/k '((a b) (c) d) (lambda (n) n))))
(is (= 0 (leaf-count/k '() (lambda (n) n))))
(is (equal? '(1) (leaf-count/k 'x list)))
(is (= 3 (leaf-count/k '(((a)) () (b (c))) (lambda (n) n))))
```

## Exercise: Follow a path

An alist can hold other alists as values, as in
`'((server . ((port . 80) (debug . #f))))`. Define
`(assoc-path/sf keys alist succeed fail)`. It follows `keys` one at a time:
it looks up the first key in `alist` with `assq`, the next key in the value
it found, and so on. When every key is found, it calls `(succeed value)`
with the last value. At the first key that is not there, or when the value to
look in is not a list, it calls `(fail key)` with that key. With no keys, it
succeeds with `alist` itself.

```stub
(define (assoc-path/sf keys alist succeed fail)
  (not-written-yet 'assoc-path/sf))
```

```hint
Recur on `keys`. Look the first key up with `(and (list? alist) (assq ...))`.
If that gives a pair, recur on the rest of the keys with the pair's `cdr`.
If not, call `fail`. Pass `succeed` and `fail` along unchanged.
```

```solution
(define (assoc-path/sf keys alist succeed fail)
  (if (null? keys)
      (succeed alist)
      (let ([entry (and (list? alist) (assq (car keys) alist))])
        (if entry
            (assoc-path/sf (cdr keys) (cdr entry) succeed fail)
            (fail (car keys))))))
```

```check
(let ([data '((server . ((port . 80) (debug . #f))) (name . "web"))]
      [ok (lambda (v) (list 'ok v))]
      [missing (lambda (key) (list 'missing key))])
  (is (equal? '(ok 80) (assoc-path/sf '(server port) data ok missing)))
  (is (equal? '(ok #f) (assoc-path/sf '(server debug) data ok missing)))
  (is (equal? '(missing user) (assoc-path/sf '(server user) data ok missing)))
  (is (equal? '(missing size) (assoc-path/sf '(name size) data ok missing)))
  (is (equal? '(ok "web") (assoc-path/sf '(name) data ok missing)))
  (is (equal? (list 'ok data) (assoc-path/sf '() data ok missing))))
```

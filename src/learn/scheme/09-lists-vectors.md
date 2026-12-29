---
title: Lists and vectors
level: intermediate
reading: TSPL4, sections 6.3 and 6.9
---
Lists are good for data that you walk from the front. This lesson shows the
builtins that search lists, and then **vectors**, which hold a fixed number of
elements and reach any one of them at once by its index.

### Association lists

An **association list** is a list of pairs, each a key and a value. A pair whose
`cdr` is not a list prints with a dot: `(cons 'apple 3)` prints as
`(apple . 3)`.

`(assq key alist)` returns the first pair whose `car` is `key`, or `#f` when
there is none.

```scheme
(define fruit-prices '((apple . 3) (pear . 5) (plum . 2)))
(list (assq 'pear fruit-prices)
      (cdr (assq 'pear fruit-prices))
      (assq 'kiwi fruit-prices))
```

`assq` compares keys with `eq?`, which is right for symbols. `assv` uses
`eqv?`, for numbers and characters. `assoc` uses `equal?`, for strings and
lists, because two strings with the same characters need not be the same
object.

```scheme
(assoc "b" '(("a" . 1) ("b" . 2)))
```

To add a key, cons a new pair onto the front. `assq` finds the first match, so
a new pair hides an older pair with the same key.

```scheme
(cdr (assq 'pear (cons (cons 'pear 6) fruit-prices)))
```

### memq and member

`(memq x lst)` returns the part of `lst` that starts with `x`, or `#f`. Every
value except `#f` counts as true, so `memq` also works as a test. `memv` uses
`eqv?`, and `member` uses `equal?`.

```scheme
(list (memq 'c '(a b c d))
      (memq 'z '(a b c))
      (member '(1) '((0) (1) (2))))
```

### list-tail and list-ref

`(list-tail lst k)` returns `lst` without its first `k` elements.
`(list-ref lst k)` returns the element at index `k`, counting from 0.

```scheme
(list (list-tail '(a b c d e) 2) (list-ref '(a b c d e) 2))
```

`list-tail` copies nothing. Its value is a part of the same list. Both must
step through `k` pairs, so they take longer the further they go.

### Vectors

`(vector x ...)` makes a vector of its arguments, and `(make-vector n x)`
makes a vector of `n` copies of `x`. A vector prints as `#(...)`.
`vector-ref` reads an element by its index, from 0, and `vector-length`
returns the number of elements. Both take the same time for any index.

```scheme
(define scores (vector 70 85 90))
(list (vector-length scores) (vector-ref scores 2) (make-vector 3 0))
```

`vector-set!` changes an element in place, as `set!` changes a variable. The
`!` marks a procedure that changes its argument.

```scheme
(vector-set! scores 0 75)
scores
```

A quoted vector such as `'#(1 2 3)` is a constant. Read it, but do not change
it. Make a vector to change with `vector` or `make-vector`.

### vector-map and vector-fill!

`vector-map` and `vector-for-each` work as `map` and `for-each` do, on
vectors. `vector-fill!` sets every element of a vector to one value.

```scheme
(vector-map (lambda (x) (* x 2)) '#(1 2 3))
(vector-map + '#(1 2) '#(10 20))
(let ([v (make-vector 4 'a)])
  (vector-fill! v 'z)
  v)
```

### Lists and vectors

`vector->list` and `list->vector` convert one to the other. Convert when the
other form suits the job better: a list to walk or build, a vector to index.

```scheme
(list (vector->list '#(a b c)) (list->vector '(1 2 3)))
```

A `do` loop over the indexes is the usual way to walk a vector.

```scheme
(let ([v (vector 4 8 15)])
  (do ([i 0 (+ i 1)]
       [total 0 (+ total (vector-ref v i))])
      ((= i (vector-length v)) total)))
```

## Exercise: Put a key

Define `(alist-put key value alist)`, which returns an association list in
which the symbol `key` has the value `value`. When `alist` has a pair for
`key`, the result has `(key . value)` in that pair's place. Otherwise the new
pair goes on the front. Do not change `alist`.

```stub
(define (alist-put key value alist)
  (not-written-yet 'alist-put))
```

```hint
Use `assq` to find out whether the key is there. If it is, `map` over the list
and make a new pair for the one whose `car` is `key`. If not, cons a new pair
onto `alist`.
```

```solution
(define (alist-put key value alist)
  (if (assq key alist)
      (map (lambda (pair) (if (eq? (car pair) key) (cons key value) pair))
           alist)
      (cons (cons key value) alist)))
```

```check
(is (equal? '((a . 1) (b . 9)) (alist-put 'b 9 '((a . 1) (b . 2)))))
(is (equal? '((c . 3) (a . 1)) (alist-put 'c 3 '((a . 1)))))
(is (equal? '((x . 0)) (alist-put 'x 0 '())))
(let* ([old (list (cons 'a 1))]
       [new (alist-put 'a 5 old)])
  (is (equal? '(((a . 5)) ((a . 1))) (list new old))))
```

## Exercise: Remove repeats

Define `(dedupe-list lst)`, which returns the elements of `lst` without
repeats, each one where it first appears. Compare elements with `equal?`, so
that two equal strings or lists count as a repeat.

```stub
(define (dedupe-list lst)
  (not-written-yet 'dedupe-list))
```

```hint
Walk the list with a named let that keeps the elements seen so far, newest
first. Skip an element that `member` finds there. At the end, reverse the
list you kept.
```

```solution
(define (dedupe-list lst)
  (let loop ([rest lst] [seen '()])
    (cond [(null? rest) (reverse seen)]
          [(member (car rest) seen) (loop (cdr rest) seen)]
          [else (loop (cdr rest) (cons (car rest) seen))])))
```

```check
(is (equal? '(a b c) (dedupe-list '(a b a c b))))
(is (equal? '() (dedupe-list '())))
(is (equal? '("x" (1) 2) (dedupe-list (list "x" (list 1) (string #\x) 2 (list 1)))))
```

## Exercise: Swap two elements

Define `(vector-swap! v i j)`, which exchanges the elements at indexes `i` and
`j` of the vector `v`, in place. Its value does not matter.

```stub
(define (vector-swap! v i j)
  (not-written-yet 'vector-swap!))
```

```hint
Keep the element at `i` in a `let`, then set index `i` from index `j`, and
index `j` from the kept element.
```

```solution
(define (vector-swap! v i j)
  (let ([kept (vector-ref v i)])
    (vector-set! v i (vector-ref v j))
    (vector-set! v j kept)))
```

```check
(let ([v (vector 'a 'b 'c 'd)])
  (vector-swap! v 0 3)
  (is (equal? '#(d b c a) v)))
(let ([v (vector 1 2 3)])
  (vector-swap! v 0 1)
  (vector-swap! v 1 2)
  (is (equal? '#(2 3 1) v)))
```

## Exercise: Rotate a vector

Define `(vector-rotate-left v k)`, which returns a new vector: the elements of
`v` moved `k` places to the left, with the first ones going round to the end.
So rotating `#(a b c d)` by 1 gives `#(b c d a)`. `k` is zero or more, and may
be larger than the length. Do not change `v`. `(modulo a n)` is the remainder
of `a` divided by `n`, from 0 to `n` minus 1.

```stub
(define (vector-rotate-left v k)
  (not-written-yet 'vector-rotate-left))
```

```hint
Make a new vector of the same length. Element `i` of the result is element
`(modulo (+ i k) n)` of `v`, where `n` is the length. Fill it with a `do` loop.
```

```solution
(define (vector-rotate-left v k)
  (let* ([n (vector-length v)]
         [out (make-vector n)])
    (do ([i 0 (+ i 1)])
        ((= i n) out)
      (vector-set! out i (vector-ref v (modulo (+ i k) n))))))
```

```check
(is (equal? '#(c d a b) (vector-rotate-left (vector 'a 'b 'c 'd) 2)))
(is (equal? '#(1 2 3) (vector-rotate-left (vector 1 2 3) 3)))
(is (equal? '#(2 3 1) (vector-rotate-left (vector 1 2 3) 4)))
(is (equal? '#() (vector-rotate-left (vector) 1)))
(let* ([v (vector 1 2 3)]
       [r (vector-rotate-left v 1)])
  (is (equal? '(#(2 3 1) #(1 2 3)) (list r v))))
```

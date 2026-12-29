---
title: Mapping and folding
level: intermediate
reading: TSPL4, sections 5.1 and 5.5
---
Many loops over a list have one of a few shapes: do something to each
element, or combine all the elements into one value. Scheme has a procedure
for each shape. You pass it a procedure that says what to do with one element,
and it does the walking.

### map

`map` calls a procedure on each element of a list, and returns a list of the
results.

```scheme
(map (lambda (x) (* x x)) '(1 2 3 4))
```

Give `map` several lists, and it takes one element from each list for each
call. The procedure must take as many arguments as there are lists, and the
lists must have the same length.

```scheme
(map + '(1 2 3) '(10 20 30))
(map list '(a b c) '(1 2 3))
```

`map` does not promise the order in which it makes its calls. Use it for the
list it builds, not for side effects.

### for-each

`for-each` calls a procedure on each element, from the first to the last, for
its side effects. It also takes several lists. Its value is unspecified.

```scheme
(for-each (lambda (name count)
            (display name)
            (display ": ")
            (display count)
            (newline))
          '(apples pears)
          '(3 5))
```

### fold-left

`(fold-left proc init lst)` combines the elements from the left. It calls
`proc` with the value so far and the next element, starting with `init`. So
`(fold-left + 0 '(1 2 3))` computes `(+ (+ (+ 0 1) 2) 3)`.

```scheme
(fold-left + 0 '(1 2 3 4))
(fold-left (lambda (best x) (if (> x best) x best)) 0 '(3 9 2))
```

`fold-left` is a loop with an accumulator, the shape from lesson 6. It runs in
constant space.

### fold-right

`(fold-right proc init lst)` combines from the right. It calls `proc` with an
element and the value for the rest of the list, so `init` meets the last
element first. Note the order of the arguments: element first, then the value.

```scheme
(fold-right cons '() '(a b c))
(fold-right (lambda (x kept) (if (> x 2) (cons x kept) kept)) '() '(1 5 2 7))
```

`fold-right` keeps the order of the list, so it suits procedures that build a
list. It must reach the end before it combines anything, so its work waits,
like a recursion that is not a tail call.

### apply

`(apply proc lst)` calls `proc` with the elements of `lst` as its arguments.
Arguments before the list are passed first.

```scheme
(apply + '(1 2 3))
(apply max 4 '(9 2))
```

`apply` is the other half of rest arguments from lesson 7: a rest parameter
turns arguments into a list, and `apply` turns a list into arguments.

### Procedures that make procedures

A procedure can return a procedure. The new procedure keeps the variables it
was made with.

```scheme
(define (offset-by n)
  (lambda (x) (+ x n)))
(map (offset-by 10) '(1 2 3))
```

A procedure can also take procedures and combine them.

```scheme
(define (do-twice f)
  (lambda (x) (f (f x))))
((do-twice (offset-by 3)) 1)
```

## Exercise: Dot product

Define `(dot-product xs ys)`, which multiplies the numbers of two lists of the
same length pair by pair, and adds up the products. The dot product of
`(1 2 3)` and `(4 5 6)` is 4 + 10 + 18, which is 32. Use `map` and `apply`.

```stub
(define (dot-product xs ys)
  (not-written-yet 'dot-product))
```

```hint
`(map * xs ys)` is the list of products. `apply` can add them up.
```

```solution
(define (dot-product xs ys)
  (apply + (map * xs ys)))
```

```check
(is (= 32 (dot-product '(1 2 3) '(4 5 6))))
(is (= 0 (dot-product '() '())))
(is (= -1 (dot-product '(1 -1) '(0 1))))
(is (= 1/2 (dot-product '(1/2) '(1))))
```

## Exercise: Reverse by folding

`reverse-by-fold` is meant to reverse a list with `fold-left`. It returns
something odd. Try it in the REPL, find out why, and fix it.

```fix
(define (reverse-by-fold lst)
  (fold-left cons '() lst))
```

```hint
`fold-left` calls its procedure with the value so far first, and the element
second. `cons` wants them the other way round. Wrap it in a `lambda` that swaps
them.
```

```solution
(define (reverse-by-fold lst)
  (fold-left (lambda (so-far x) (cons x so-far)) '() lst))
```

```check
(is (equal? '(3 2 1) (reverse-by-fold '(1 2 3))))
(is (equal? '(a) (reverse-by-fold '(a))))
(is (equal? '(c (a b)) (reverse-by-fold '((a b) c))))
```

## Exercise: Compose procedures

Define `(compose-all f ...)`, which takes any number of procedures of one
argument, and returns a procedure of one argument. It applies the procedures
from right to left: `((compose-all car cdr) '(a b c))` is `(car (cdr '(a b c)))`,
which is `b`. With no procedures, it returns its argument as it is. Use
`fold-right`.

```stub
(define (compose-all . procs)
  (not-written-yet 'compose-all))
```

```hint
Return `(lambda (x) ...)`. In its body, fold right over the procedures, with
`x` as the initial value, and a procedure that applies each one to the value
so far.
```

```solution
(define (compose-all . procs)
  (lambda (x)
    (fold-right (lambda (f value) (f value)) x procs)))
```

```check
(is (eq? 'b ((compose-all car cdr) '(a b c))))
(is (= 7 ((compose-all) 7)))
(is (= 21 ((compose-all (lambda (x) (* x 3)) (lambda (x) (+ x 4))) 3)))
(is (= 13 ((compose-all (lambda (x) (+ x 4)) (lambda (x) (* x 3))) 3)))
```

## Exercise: Count where

Define `(count-where pred lst)`, which returns how many elements of `lst` make
the predicate `pred` true. Use `fold-left`.

```stub
(define (count-where pred lst)
  (not-written-yet 'count-where))
```

```hint
Start the fold at 0. For each element, add 1 to the count when `(pred x)` is
true, and keep the count when it is not.
```

```solution
(define (count-where pred lst)
  (fold-left (lambda (count x) (if (pred x) (+ count 1) count)) 0 lst))
```

```check
(is (= 2 (count-where even? '(1 2 3 4))))
(is (= 0 (count-where symbol? '())))
(is (= 3 (count-where (lambda (x) (> x 0)) '(5 -1 2 9))))
(is (= 1 (count-where null? '((a) () (b c)))))
```

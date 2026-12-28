---
title: Simple recursion
level: beginner
reading: TSPL4, section 2.8
---
Scheme has no loop statement in its core. To do something many times, a
procedure calls itself on a smaller problem. That is **recursion**. Every
recursive procedure has two parts: a **base case**, which answers at once,
and a **recursive case**, which makes the problem smaller and calls the
procedure again.

### Recursion on numbers

This procedure adds the whole numbers from 1 to `n`. The base case is 0,
whose sum is 0. Any other `n` is `n` plus the sum up to `n - 1`.

```scheme
(define (sum-up-to n)
  (if (= n 0)
      0
      (+ n (sum-up-to (- n 1)))))
(sum-up-to 10)
```

Each call waits for the smaller call to answer, then adds its own `n`. The
calls stop because `n` gets smaller each time and reaches 0. A recursion
without a base case it can reach never stops.

### Recursion on lists

A list is either empty, or a pair of a first element and a shorter list. So
a procedure on lists asks `null?` for the base case, and recurs on the
`cdr`. This one counts the elements of a list.

```scheme
(define (count-items lst)
  (if (null? lst)
      0
      (+ 1 (count-items (cdr lst)))))
(count-items '(a b c d))
```

### Building a list

A procedure that returns a list builds it with `cons`, one element per call.
The base case returns `'()`, which ends the new list.

```scheme
(define (double-all nums)
  (if (null? nums)
      '()
      (cons (* 2 (car nums)) (double-all (cdr nums)))))
(double-all '(1 2 3))
```

The same shape can skip elements. This one keeps only the numbers.

```scheme
(define (numbers-only lst)
  (cond [(null? lst) '()]
        [(number? (car lst)) (cons (car lst) (numbers-only (cdr lst)))]
        [else (numbers-only (cdr lst))]))
(numbers-only '(1 a 2 "b" 3))
```

### Carrying an answer along

Some procedures pass a second argument that holds the answer so far. Each
call updates it, and when the list runs out, the base case returns it. This one finds the largest number in a list that is not empty.

```scheme
(define (largest-so-far nums best)
  (cond [(null? nums) best]
        [(> (car nums) best) (largest-so-far (cdr nums) (car nums))]
        [else (largest-so-far (cdr nums) best)]))
(define (largest-of nums)
  (largest-so-far (cdr nums) (car nums)))
(largest-of '(3 9 2 7))
```

### Trees

A list can hold lists, which can hold lists. Seen this way, a nested list is
a **tree**. A tree is either a pair, with a `car` and a `cdr` that are trees
too, or a leaf that is not a pair. A procedure on trees recurs on both the
`car` and the `cdr`.

```scheme
(define (symbol-count-in tree)
  (cond [(symbol? tree) 1]
        [(pair? tree) (+ (symbol-count-in (car tree))
                         (symbol-count-in (cdr tree)))]
        [else 0]))
(symbol-count-in '(a (b 1 (c)) () d))
```

The empty list is a leaf that is not a symbol, so it counts 0.

## Exercise: Count one item

Define `(occurrences-of x lst)`, which returns how many elements of `lst` are
`eqv?` to `x`. It looks only at the top level of `lst`.

```stub
(define (occurrences-of x lst)
  (not-written-yet 'occurrences-of))
```

```hint
The empty list has 0. Otherwise, count the `cdr`, and add 1 when the `car`
is `eqv?` to `x`.
```

```solution
(define (occurrences-of x lst)
  (cond [(null? lst) 0]
        [(eqv? (car lst) x) (+ 1 (occurrences-of x (cdr lst)))]
        [else (occurrences-of x (cdr lst))]))
```

```check
(is (= 3 (occurrences-of 'a '(a b a c a))))
(is (= 0 (occurrences-of 'z '(a b c))))
(is (= 0 (occurrences-of 'a '())))
(is (= 1 (occurrences-of 2 '(1 2 (2)))))
```

## Exercise: Join two lists

Define `(join-two-lists a b)`, which returns a list of the elements of `a`
followed by the elements of `b`. Do not use `append`.

```stub
(define (join-two-lists a b)
  (not-written-yet 'join-two-lists))
```

```hint
Recur on `a` only. When `a` is empty, the answer is `b`. Otherwise `cons`
the `car` of `a` onto the join of its `cdr` and `b`.
```

```solution
(define (join-two-lists a b)
  (if (null? a)
      b
      (cons (car a) (join-two-lists (cdr a) b))))
```

```check
(is (equal? '(1 2 3 4) (join-two-lists '(1 2) '(3 4))))
(is (equal? '(x) (join-two-lists '() '(x))))
(is (equal? '(x) (join-two-lists '(x) '())))
(is (equal? '() (join-two-lists '() '())))
```

## Exercise: Reverse a list

Define `(flip-list lst)`, which returns the elements of `lst` in the opposite
order. Do not use `reverse`. Write the helper `(flip-onto lst acc)` too: it
puts the elements of `lst`, in the opposite order, on the front of `acc`.

```stub
(define (flip-list lst)
  (not-written-yet 'flip-list))

(define (flip-onto lst acc)
  (not-written-yet 'flip-onto))
```

```hint
`flip-onto` carries the answer along, as `largest-so-far` does. Each call
moves the `car` of `lst` onto `acc`. `flip-list` calls it with `'()` as the
start of the answer.
```

```solution
(define (flip-list lst)
  (flip-onto lst '()))

(define (flip-onto lst acc)
  (if (null? lst)
      acc
      (flip-onto (cdr lst) (cons (car lst) acc))))
```

```check
(is (equal? '(c b a) (flip-list '(a b c))))
(is (equal? '((2 3) 1) (flip-list '(1 (2 3)))))
(is (equal? '() (flip-list '())))
(is (equal? '(2 1 9) (flip-onto '(1 2) '(9))))
```

## Exercise: Sum a tree

`tree-sum` should add every number in a tree, at any depth, and skip leaves
that are not numbers. It works on a flat list of numbers, but it fails on
nested lists. Find the bug and fix it.

```fix
(define (tree-sum tree)
  (cond [(number? tree) tree]
        [(pair? tree) (+ (car tree) (tree-sum (cdr tree)))]
        [else 0]))
```

```hint
Try `(tree-sum '((1 2) 3))`. Compare the `pair?` clause with
`symbol-count-in`: which part of the pair is not treated as a tree?
```

```solution
(define (tree-sum tree)
  (cond [(number? tree) tree]
        [(pair? tree) (+ (tree-sum (car tree)) (tree-sum (cdr tree)))]
        [else 0]))
```

```check
(is (= 6 (tree-sum '(1 2 3))))
(is (= 10 (tree-sum '(1 (2 3) ((4))))))
(is (= 3 (tree-sum '(a 1 (b 2) ()))))
(is (= 0 (tree-sum '())))
```

---
title: Expressions and lists
level: beginner
reading: TSPL4, sections 2.1–2.3
---
A Scheme program is made of expressions. You type one, Scheme evaluates it,
and you get its value. This lesson shows the two kinds of expression you will
use most: procedure calls and lists.

### Procedure calls

A procedure call is a list. The first element names the procedure, and the
others are its arguments. Scheme evaluates every element, then applies the
procedure to the arguments.

```scheme
(+ 1 2 3)
```

Calls nest. Scheme evaluates the inner calls first, because their values are
the arguments of the outer call.

```scheme
(* (+ 2 3) (- 10 4))
```

Numbers, strings and the booleans `#t` and `#f` evaluate to themselves.

### Quoting

A list is also data. To get a list as a value, and not call it, put a quote
in front of it. `'(a b c)` is short for `(quote (a b c))`.

```scheme
'(+ 1 2)
```

The quote stops evaluation: the value is the list of three elements, not 3.
A quoted name, such as `'apple`, is a **symbol**.

### Building lists

`cons` puts an element on the front of a list. `list` makes a list of its
arguments. `'()` is the empty list.

```scheme
(list (cons 'a '(b c)) (cons 'a '()) (list 'a 'b 'c))
```

### Taking lists apart

`car` returns the first element of a list, and `cdr` returns the list of the
other elements.

```scheme
(list (car '(a b c)) (cdr '(a b c)) (car (cdr '(a b c))))
```

`null?` asks whether a list is empty, and `pair?` asks whether it has a
first element. A name that ends in `?` is a **predicate**: it answers `#t`
or `#f`.

```scheme
(list (null? '()) (null? '(a)) (pair? '(a)))
```

### Defining a procedure

`define` gives a name to a procedure. The next lesson explains `lambda`,
which `define` uses here behind the scenes. For now, read
`(define (name arg ...) body)` as "a procedure called name, whose value is
body".

```scheme
(define (double x) (* 2 x))
(double 21)
```

## Exercise: The second element

Define `(second-of lst)`, which returns the second element of the list `lst`.
Use `car` and `cdr`.

```stub
(define (second-of lst)
  (not-written-yet 'second-of))
```

```hint
The second element is the first element of the list's `cdr`.
```

```solution
(define (second-of lst)
  (car (cdr lst)))
```

```check
(is (eq? 'b (second-of '(a b c))))
(is (equal? '(x) (second-of '(1 (x) 2))))
```

## Exercise: Swap the first two

Define `(swap-first-two lst)`, which returns a new list with the first two
elements of `lst` swapped. `lst` has at least two elements.

```stub
(define (swap-first-two lst)
  (not-written-yet 'swap-first-two))
```

```hint
Use `cons` twice: the second element goes onto the first element, which goes
onto everything after the first two, `(cdr (cdr lst))`.
```

```solution
(define (swap-first-two lst)
  (cons (car (cdr lst))
        (cons (car lst) (cdr (cdr lst)))))
```

```check
(is (equal? '(b a c d) (swap-first-two '(a b c d))))
(is (equal? '(2 1) (swap-first-two '(1 2))))
```

## Exercise: Wrap a value

Define `(wrap x)`, which returns a list of one element: `x`. Then
`(wrap (wrap 'a))` is `((a))`.

```stub
(define (wrap x)
  (not-written-yet 'wrap))
```

```hint
`(list x)` and `(cons x '())` both make it.
```

```solution
(define (wrap x)
  (list x))
```

```check
(is (equal? '(a) (wrap 'a)))
(is (equal? '((a)) (wrap (wrap 'a))))
(is (equal? '(()) (wrap '())))
```

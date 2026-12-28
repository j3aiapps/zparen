---
title: Local names and procedures
level: beginner
reading: TSPL4, sections 2.4–2.5
---
Lesson 1 named things with `define`, and every name lived at the top level.
This lesson gives names to values for a short time with `let`, and makes
procedures with `lambda`. A procedure is a value like a number or a list, so
you can pass it to another procedure, or return it.

### let

`let` binds names to values, then evaluates its body with those names in
scope. Each binding is a pair of a name and an expression, in square
brackets.

```scheme
(let ([x 4] [y 5])
  (+ (* x x) (* y y)))
```

Use `let` when a value is needed more than once. Scheme computes it one time,
and the name says what it is.

```scheme
(let ([total (+ 12 30 8)])
  (list total (/ total 2)))
```

The names exist only inside the body. Outside the `let`, `total` means
nothing.

### Nested let

A `let` can hold another `let`. The inner one can use the outer names. When
the inner `let` binds a name the outer one bound too, the inner binding
**shadows** the outer one inside the inner body.

```scheme
(let ([a 1])
  (let ([b (+ a 10)] [a 100])
    (list a b)))
```

The value is `(100 11)`. The expressions in one `let` are evaluated before its
names exist, so `(+ a 10)` sees the outer `a`, which is 1.

### lambda

`lambda` makes a procedure. Its first part lists the parameters, and the rest
is the body. The procedure has no name. You can call it at once, as the first
element of a call.

```scheme
((lambda (n) (* n 3)) 7)
```

A procedure is a value, so `let` can bind a name to it.

```scheme
(let ([triple (lambda (n) (* n 3))])
  (triple (triple 2)))
```

Names such as `+` and `car` are bound to procedures in the same way. `let`
can bind a new name to one of them: `(let ([add +]) (add 2 3))` is 5.

### define and lambda

`(define (name arg ...) body)` from lesson 1 is a short way to write a
`define` whose value is a `lambda`. These two definitions mean the same thing.

```scheme
(define half-of (lambda (n) (/ n 2)))
(define (half-again n) (/ n 2))
(list (half-of 10) (half-again 10))
```

### Procedures as arguments

`map` takes a procedure and a list. It calls the procedure on each element,
and returns the list of the results. A `lambda` is a quick way to write the
procedure in place.

```scheme
(map (lambda (n) (+ n 1)) '(1 2 3))
```

You can write procedures that take a procedure, too. This one applies `f` to
both elements of a two-element list.

```scheme
(define (on-both f pair-list)
  (list (f (car pair-list)) (f (car (cdr pair-list)))))
(on-both (lambda (s) (list s s)) '(x y))
```

### Procedures that return procedures

A `lambda` inside a procedure makes a new procedure each time the outer one
runs. The new procedure keeps the outer parameters it uses.

```scheme
(define (times-by k)
  (lambda (n) (* n k)))
(let ([ten-times (times-by 10)])
  (ten-times 4))
```

`(times-by 10)` returns a procedure. That procedure remembers that `k` is 10.

### Any number of arguments

A parameter list can end with a dot and one more name. That name gets a list
of the remaining arguments. A `lambda` with a single name, and no
parentheses, gets all of its arguments as a list.

```scheme
(define (first-and-others first . others)
  (list first others))
(list (first-and-others 1 2 3) ((lambda all all) 'a 'b))
```

`list` itself works this way: it returns the list of its arguments.

## Exercise: Add a tip

Define `(bill-with-tip bill percent)`. `bill` is a whole number of cents, and
`percent` is a whole number. Return a list of three numbers: the bill, the
tip, and the total. The tip is `(quotient (* bill percent) 100)`, which
drops any part of a cent. Use `let` so the tip is computed one time.

```stub
(define (bill-with-tip bill percent)
  (not-written-yet 'bill-with-tip))
```

```hint
`(let ([tip (quotient (* bill percent) 100)]) ...)` names the tip. The body
is `(list bill tip (+ bill tip))`.
```

```solution
(define (bill-with-tip bill percent)
  (let ([tip (quotient (* bill percent) 100)])
    (list bill tip (+ bill tip))))
```

```check
(is (equal? '(2000 300 2300) (bill-with-tip 2000 15)))
(is (equal? '(999 199 1198) (bill-with-tip 999 20)))
(is (equal? '(500 0 500) (bill-with-tip 500 0)))
```

## Exercise: Call it twice

Define `(call-twice f x)`, which calls `f` on `x`, then calls `f` again on
the result. So `(call-twice f x)` is `(f (f x))`.

```stub
(define (call-twice f x)
  (not-written-yet 'call-twice))
```

```solution
(define (call-twice f x)
  (f (f x)))
```

```check
(is (= 12 (call-twice (lambda (n) (* n 2)) 3)))
(is (equal? '((a)) (call-twice list 'a)))
(is (equal? '(c) (call-twice cdr '(a b c))))
```

## Exercise: A line

Define `(make-linear m b)`. It returns a procedure of one argument `x` that
returns `m` times `x`, plus `b`.

```stub
(define (make-linear m b)
  (not-written-yet 'make-linear))
```

```hint
Return `(lambda (x) ...)`. The body can use `m` and `b`, because the
`lambda` is inside `make-linear`.
```

```solution
(define (make-linear m b)
  (lambda (x) (+ (* m x) b)))
```

```check
(is (= 7 ((make-linear 2 1) 3)))
(is (= -5 ((make-linear 0 -5) 100)))
(is (equal? '(1 4 7) (map (make-linear 3 1) '(0 1 2))))
```

## Exercise: Tag each item

Define `(tag-each tag item ...)`, which takes a tag and any number of items.
It returns a list with one element per item: a two-element list of the tag
and the item. With no items, it returns the empty list.

```stub
(define (tag-each tag . items)
  (not-written-yet 'tag-each))
```

```hint
`items` is a list. Use `map` with a `lambda` that makes `(list tag item)`.
```

```solution
(define (tag-each tag . items)
  (map (lambda (item) (list tag item)) items))
```

```check
(is (equal? '((fruit apple) (fruit pear)) (tag-each 'fruit 'apple 'pear)))
(is (equal? '((n 1)) (tag-each 'n 1)))
(is (equal? '() (tag-each 'empty)))
```

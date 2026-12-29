---
title: Procedures and bindings
level: intermediate
reading: TSPL4, chapter 4
---
So far each procedure has taken a fixed number of arguments and returned one
value, and each `let` has bound its variables all at once. This lesson shows
the other ways to take arguments, to bind local names, and to return more than
one value.

### Rest arguments

Put a dot before the last parameter, and it is bound to a list of all the
arguments that are left over. With no parameters before the dot, the procedure
takes any number of arguments.

```scheme
(define (count-args . args)
  (length args))
(list (count-args) (count-args 'a 'b 'c))
```

Parameters before the dot are required, as usual.

```scheme
(define (greet-all greeting . names)
  (cons greeting names))
(greet-all 'hello 'ann 'bo)
```

The same works with `lambda`. A single name in place of the parameter list
gets all the arguments: `((lambda args args) 1 2 3)` is `(1 2 3)`.

```scheme
((lambda args args) 1 2 3)
```

### case-lambda

`case-lambda` makes a procedure that does different things for different
numbers of arguments. Each clause has a parameter list and a body. A call uses
the first clause whose parameter list fits the number of arguments.

```scheme
(define area-of
  (case-lambda
    [(side) (* side side)]
    [(width height) (* width height)]))
(list (area-of 3) (area-of 2 5))
```

A call that fits no clause raises an exception. A clause may also have a rest
parameter, to take any number of arguments past a minimum.

### let*

The initial values of a `let` cannot see the variables of that `let`. `let*`
binds its variables one at a time, from left to right, so each initial value
can use the ones before it.

```scheme
(let* ([x 2]
       [y (* x 10)]
       [z (+ x y)])
  (list x y z))
```

### letrec

A local procedure that calls itself needs its own name in scope. `letrec`
gives it that: each initial value can refer to every variable of the
`letrec`. The values are usually `lambda` expressions, which may also call
each other.

```scheme
(letrec ([even-steps? (lambda (n) (if (= n 0) #t (odd-steps? (- n 1))))]
         [odd-steps? (lambda (n) (if (= n 0) #f (even-steps? (- n 1))))])
  (list (even-steps? 10) (odd-steps? 7)))
```

### Internal defines

A `define` at the start of a body makes a local name, as `letrec` does. Most
Scheme code writes local helpers this way, because it reads like top-level
code.

```scheme
(define (hypotenuse a b)
  (define (square x) (* x x))
  (sqrt (+ (square a) (square b))))
(hypotenuse 3 4)
```

`square` exists only inside `hypotenuse`. The top level does not see it.

### Multiple values

`(values a b)` returns two values at once. They are not a list: the code that
receives them must expect two. `call-with-values` takes a procedure of no
arguments that produces values, and a procedure that consumes them as its
arguments.

```scheme
(call-with-values (lambda () (values 1 2)) +)
```

`let-values` binds the values to names. Each binding has a list of names and
one expression. The Chez builtin `div-and-mod` returns two values: a quotient
and a remainder.

```scheme
(let-values ([(q r) (div-and-mod 17 5)])
  (list q r))
```

Use multiple values when a procedure computes two results in one pass, and
the caller wants both.

## Exercise: The average

Define `(average-of x . more)`, which returns the average of one or more
numbers. `(average-of 4)` is 4, and `(average-of 1 2 3 4)` is 5/2.

```stub
(define (average-of x . more)
  (not-written-yet 'average-of))
```

```hint
Walk down `more` with a named let that keeps a total and a count. Start the
total at `x` and the count at 1.
```

```solution
(define (average-of x . more)
  (let loop ([rest more] [total x] [count 1])
    (if (null? rest)
        (/ total count)
        (loop (cdr rest) (+ total (car rest)) (+ count 1)))))
```

```check
(is (= 4 (average-of 4)))
(is (= 2 (average-of 1 2 3)))
(is (= 5/2 (average-of 1 2 3 4)))
(is (= 0 (average-of -3 3)))
```

## Exercise: A span of numbers

Define `span-list` with `case-lambda`. `(span-list end)` returns the integers
from 0 up to, not including, `end`. `(span-list start end)` starts at `start`.
`(span-list start end step)` counts up by `step`, which is positive. When
`start` is not below `end`, the list is empty.

```stub
(define (span-list . args)
  (not-written-yet 'span-list))
```

```hint
Let the one- and two-argument clauses call `span-list` with the missing
arguments filled in. Only the three-argument clause does the work.
```

```solution
(define span-list
  (case-lambda
    [(end) (span-list 0 end 1)]
    [(start end) (span-list start end 1)]
    [(start end step)
     (if (>= start end)
         '()
         (cons start (span-list (+ start step) end step)))]))
```

```check
(is (equal? '(0 1 2 3) (span-list 4)))
(is (equal? '() (span-list 0)))
(is (equal? '(3 4 5) (span-list 3 6)))
(is (equal? '(0 5 10) (span-list 0 11 5)))
(is (equal? '() (span-list 5 2)))
```

## Exercise: Smallest and largest

Define `(min-and-max lst)`, which returns two values: the smallest and the
largest number in the non-empty list `lst`. Walk the list once.

```stub
(define (min-and-max lst)
  (not-written-yet 'min-and-max))
```

```hint
Use a named let that carries the smallest and largest so far, both starting at
`(car lst)`. At the end, return them with `values`.
```

```solution
(define (min-and-max lst)
  (let loop ([rest (cdr lst)] [lo (car lst)] [hi (car lst)])
    (if (null? rest)
        (values lo hi)
        (loop (cdr rest) (min lo (car rest)) (max hi (car rest))))))
```

```check
(is (equal? '(1 9) (call-with-values (lambda () (min-and-max '(3 1 9 4))) list)))
(is (equal? '(5 5) (call-with-values (lambda () (min-and-max '(5))) list)))
(let-values ([(lo hi) (min-and-max '(-2 -8 0 -1))])
  (is (equal? '(-8 0) (list lo hi))))
```

## Exercise: Evens and odds

Define `(evens-and-odds lst)`, which returns two values: a list of the even
integers in `lst` and a list of the odd ones, each in their order in `lst`.
Use recursion and `let-values`.

```stub
(define (evens-and-odds lst)
  (not-written-yet 'evens-and-odds))
```

```hint
For an empty list, return `(values '() '())`. Otherwise, bind the two lists for
`(cdr lst)` with `let-values`, and put `(car lst)` on the front of one of them.
```

```solution
(define (evens-and-odds lst)
  (if (null? lst)
      (values '() '())
      (let-values ([(evens odds) (evens-and-odds (cdr lst))])
        (if (even? (car lst))
            (values (cons (car lst) evens) odds)
            (values evens (cons (car lst) odds))))))
```

```check
(is (equal? '((2 4) (1 3 5)) (call-with-values (lambda () (evens-and-odds '(1 2 3 4 5))) list)))
(is (equal? '(() ()) (call-with-values (lambda () (evens-and-odds '())) list)))
(is (equal? '((8 0) ()) (call-with-values (lambda () (evens-and-odds '(8 0))) list)))
(is (equal? '(() (-3)) (call-with-values (lambda () (evens-and-odds '(-3))) list)))
```

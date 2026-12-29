---
title: Tail calls and loops
level: intermediate
reading: TSPL4, sections 3.2 and 5.4
---
Scheme has no `while` or `for` statement that you must use. A loop is a
procedure that calls itself. This lesson shows why such a loop costs no more
than a loop in other languages, and two forms that make loops short to write:
named `let` and `do`.

### Tail position

A call is in **tail position** when its value is the value of the whole
procedure. When it returns, nothing is left to do. Here the call to
`count-steps-down` is the last thing that happens, so it is a **tail call**.

```scheme
(define (count-steps-down n)
  (if (= n 0)
      'done
      (count-steps-down (- n 1))))
(count-steps-down 10)
```

The last expression of a body is in tail position. So are both branches of an
`if`, the last expression of a `cond` clause, and the body of a `let`. The
arguments of a call are never in tail position.

### Waiting work

In this procedure the recursive call is not a tail call. After it returns,
`+` must still add `n` to its value.

```scheme
(define (add-up-to n)
  (if (= n 0)
      0
      (+ n (add-up-to (- n 1)))))
(add-up-to 100)
```

Scheme must remember each `+` that waits for a value. For `(add-up-to 100000)`
it remembers 100000 additions at the same time. The memory it uses grows with
`n`.

### Accumulators

Move the waiting work into an extra argument, an **accumulator**. Each call
does its addition first, and passes the running total to the next call. The
recursive call is then in tail position.

```scheme
(define (add-up-to-acc n total)
  (if (= n 0)
      total
      (add-up-to-acc (- n 1) (+ total n))))
(add-up-to-acc 100 0)
```

The accumulator adds the numbers in a different order: 100 first, 1 last. For
`+` the order does not matter. For `cons` it does, as the second exercise
shows.

### Why the stack does not grow

A call usually keeps a **frame**: a record of where to return, and of the work
that is left to do there. A tail call leaves no work in the caller, so Scheme
drops the caller's frame before it jumps. The Scheme standard requires this.
A loop of a million tail calls uses no more memory than a loop of ten.

```scheme
(add-up-to-acc 1000000 0)
```

That is why Scheme needs no `while`. A tail call is a jump that also passes
arguments.

### Named let

An accumulator needs a starting value, and each caller must give it. A
**named let** defines the loop and calls it at once.
`(let loop ([var init] ...) body)` binds `loop` to a procedure of the
variables, then calls it with the initial values. Inside the body, `loop` is
the procedure. The name `loop` is only a custom.

```scheme
(define (add-up-to-loop n)
  (let loop ([i n] [total 0])
    (if (= i 0)
        total
        (loop (- i 1) (+ total i)))))
(add-up-to-loop 100)
```

### do

`do` is a loop form built on the same idea. Each variable has an initial value
and a step expression. Before each turn, `do` evaluates the test. When the test
is true, `do` stops and returns the value of the expressions after it.
Otherwise it computes every step, with the old values, and goes round again.

```scheme
(do ([i 0 (+ i 1)]
     [squares '() (cons (* i i) squares)])
    ((= i 5) squares))
```

A `do` can also have a body after the test clause. It runs on each turn, for
its side effects, such as output.

```scheme
(do ([i 3 (- i 1)])
    ((= i 0) 'liftoff)
  (display i)
  (newline))
```

## Exercise: Sum of digits

Define `(sum-of-digits n)`, which returns the sum of the decimal digits of the
non-negative integer `n`. The sum for 0 is 0. Use an accumulator, so that the
recursive call is a tail call. `(remainder n 10)` is the last digit of `n`, and
`(quotient n 10)` is `n` without its last digit.

```stub
(define (sum-of-digits n)
  (not-written-yet 'sum-of-digits))
```

```hint
Use a named let with two variables: the number that is left, and the total so
far. When the number is 0, return the total.
```

```solution
(define (sum-of-digits n)
  (let loop ([n n] [total 0])
    (if (= n 0)
        total
        (loop (quotient n 10) (+ total (remainder n 10))))))
```

```check
(is (= 0 (sum-of-digits 0)))
(is (= 7 (sum-of-digits 7)))
(is (= 15 (sum-of-digits 12345)))
(is (= 1 (sum-of-digits 1000000)))
(is (= 1 (sum-of-digits (expt 10 50))))
```

## Exercise: Reverse onto a list

Define `(reverse-onto lst tail)`, which puts the elements of `lst`, last first,
in front of the list `tail`. So `(reverse-onto '(1 2 3) '(a))` is
`(3 2 1 a)`, and `(reverse-onto lst '())` reverses `lst`. Make the recursive
call a tail call. Do not use `reverse` or `append`.

```stub
(define (reverse-onto lst tail)
  (not-written-yet 'reverse-onto))
```

```hint
`tail` is the accumulator. Each call takes the first element of `lst` and
conses it onto `tail`.
```

```solution
(define (reverse-onto lst tail)
  (if (null? lst)
      tail
      (reverse-onto (cdr lst) (cons (car lst) tail))))
```

```check
(is (equal? '(3 2 1 a) (reverse-onto '(1 2 3) '(a))))
(is (equal? '(c b a) (reverse-onto '(a b c) '())))
(is (equal? '(x y) (reverse-onto '() '(x y))))
(is (= 100000 (length (reverse-onto (make-list 100000 'z) '()))))
```

## Exercise: Fast Fibonacci

The Fibonacci numbers start 0, 1, and each next one is the sum of the two
before it: 0, 1, 1, 2, 3, 5, 8, and so on. Define `(fast-fib n)`, which
returns the `n`th one, counted from 0. A procedure that calls itself twice for
each number takes years for `n` = 90. Carry the last two numbers in a named
let instead, and step them `n` times.

```stub
(define (fast-fib n)
  (not-written-yet 'fast-fib))
```

```hint
Start with `a` = 0 and `b` = 1. One step makes `a` the old `b`, and `b` the old
`a` plus the old `b`. After `n` steps, `a` is the answer.
```

```solution
(define (fast-fib n)
  (let loop ([i 0] [a 0] [b 1])
    (if (= i n)
        a
        (loop (+ i 1) b (+ a b)))))
```

```check
(is (= 0 (fast-fib 0)))
(is (= 1 (fast-fib 1)))
(is (= 1 (fast-fib 2)))
(is (= 55 (fast-fib 10)))
(is (= 2880067194370816120 (fast-fib 90)))
```

## Exercise: Collatz steps

Take a positive integer. If it is even, halve it. If it is odd, multiply it by
3 and add 1. Do this again and again, and you come to 1, for every number that
anyone has tried. Define `(collatz-steps n)`, which returns how many steps it
takes from `n` to 1. Write it with `do`. `(even? n)` asks whether `n` is even.

```stub
(define (collatz-steps n)
  (not-written-yet 'collatz-steps))
```

```hint
Use two `do` variables: the number, and a count of the steps. The test is
`(= n 1)`, and its result is the count. The step of the number is an `if`.
```

```solution
(define (collatz-steps n)
  (do ([n n (if (even? n) (quotient n 2) (+ (* 3 n) 1))]
       [steps 0 (+ steps 1)])
      ((= n 1) steps)))
```

```check
(is (= 0 (collatz-steps 1)))
(is (= 1 (collatz-steps 2)))
(is (= 8 (collatz-steps 6)))
(is (= 111 (collatz-steps 27)))
```

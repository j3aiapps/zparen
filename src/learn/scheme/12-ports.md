---
title: Input and output with string ports
level: intermediate
reading: TSPL4, chapter 7
---
A **port** is a place that characters go to or come from. `display` sends
characters to the current output port, which is usually the REPL. A string
port keeps them in a string instead. A program can then build text as it
goes, or read data out of a string. This lesson uses string ports only.
File ports work the same way, with other procedures to open them.

### write and display

`write` prints a value so that `read` can read it back: a string keeps its
quotes, and a character prints as `#\x`. `display` prints a value for
people: a string or a character prints as its bare text. Numbers and
symbols print the same both ways.

```scheme
(begin (write "two words") (newline)
       (display "two words") (newline)
       (write #\x) (display #\x) (newline))
```

Each printing procedure takes a port as an optional last argument:
`(display x port)`, `(write x port)`, `(write-char c port)` and
`(newline port)`. Without one, it uses `(current-output-port)`.

### Writing to a string

`open-output-string` makes an empty output string port. Print to it, then
`get-output-string` returns the text. In Chez, `get-output-string` also
empties the port, so the next text starts fresh.

```scheme
(define out (open-output-string))
(display "total: " out)
(write 42 out)
(write-char #\! out)
(get-output-string out)
```

```scheme
(begin (display "again" out)
       (get-output-string out))
```

`call-with-string-output-port` makes a new port, calls a procedure with it,
and returns the text when the procedure returns. You do not need a name for
the port outside the procedure.

```scheme
(call-with-string-output-port
  (lambda (port)
    (for-each (lambda (x) (write x port) (display " " port))
              (list 1 "b" #\c))))
```

`with-output-to-string` takes a procedure of no arguments. While it runs, a
new string port is the current output port, so `display` and `write`
without a port go into the string. Use it to catch what a procedure prints.

```scheme
(with-output-to-string
  (lambda ()
    (display "line one")
    (newline)
    (display "line two")))
```

### Reading from a string

`open-input-string` makes an input port that reads from a string.
`read-char` takes the next character, and `peek-char` returns it without
taking it. At the end of the text, both return the **eof object**, which
`eof-object?` recognizes.

```scheme
(define in (open-input-string "hi"))
(let* ([a (peek-char in)] [b (read-char in)] [c (read-char in)] [d (read-char in)])
  (list a b c (eof-object? d)))
```

`read` takes the next whole datum: a number, a symbol, a string, a list, as
`write` prints it. It is the reader that Scheme uses on your own code.

```scheme
(define data (open-input-string "42 (a \"b\") done"))
(let* ([x (read data)] [y (read data)] [z (read data)] [end (read data)])
  (list x y z (eof-object? end)))
```

That is why `write` and `read` belong together. What one writes, the other
reads back as an equal value.

```scheme
(let ([value (list 1 "two" #\3 'four)])
  (equal? value
          (read (open-input-string
                 (with-output-to-string (lambda () (write value)))))))
```

### A loop over a port

A reader usually runs in a loop that stops at the eof object. This one
counts the digits in a string.

```scheme
(define (count-digit-chars text)
  (let ([port (open-input-string text)])
    (let loop ([n 0])
      (let ([c (read-char port)])
        (cond [(eof-object? c) n]
              [(char-numeric? c) (loop (+ n 1))]
              [else (loop n)])))))
(count-digit-chars "R2-D2 and C-3PO")
```

## Exercise: A line of values

Define `(comma-line items)`. It returns a string of the elements of the list
`items`, each printed by `display`, with a comma between each two. So
`(comma-line '(1 "two" three))` is `"1,two,three"`. Use a string output
port.

```stub
(define (comma-line items)
  (not-written-yet 'comma-line))
```

```hint
In `call-with-string-output-port`, display the first item, then use
`for-each` on the others to display a comma and the item. Test for an empty
list first.
```

```solution
(define (comma-line items)
  (call-with-string-output-port
    (lambda (port)
      (unless (null? items)
        (display (car items) port)
        (for-each (lambda (x) (display "," port) (display x port))
                  (cdr items))))))
```

```check
(is (string=? "1,two,three" (comma-line '(1 "two" three))))
(is (string=? "solo" (comma-line '(solo))))
(is (string=? "a b,#t,x" (comma-line (list "a b" #t #\x))))
(is (string=? "" (comma-line '())))
```

## Exercise: Read every datum

Define `(read-every-datum text)`. It returns a list of all the data in the
string `text`, in order, as `read` reads them.

```stub
(define (read-every-datum text)
  (not-written-yet 'read-every-datum))
```

```hint
Open an input string port, then loop: `read` one datum, and stop at the eof
object. Collect the data in a list and `reverse` it at the end, or `cons`
each datum onto the result of the next step.
```

```solution
(define (read-every-datum text)
  (let ([port (open-input-string text)])
    (let loop ([data '()])
      (let ([x (read port)])
        (if (eof-object? x)
            (reverse data)
            (loop (cons x data)))))))
```

```check
(is (equal? '(1 (a b) "c" #\d) (read-every-datum "1 (a b) \"c\" #\\d")))
(is (equal? '(x) (read-every-datum "x")))
(is (equal? '((1 . 2) #t) (read-every-datum " (1 . 2)\n #t ")))
(is (equal? '() (read-every-datum "   ")))
```

## Exercise: Split into words

Define `(text->words text)`. It returns a list of the words in the string
`text`, in order. A word is a run of characters that are not whitespace.
Read the text one character at a time from a string input port, and collect
each word in a string output port.

```stub
(define (text->words text)
  (not-written-yet 'text->words))
```

```hint
Loop with two variables: the list of words so far, and whether you are in a
word. Write each non-whitespace character to the output port. At whitespace
or at the end, if you are in a word, `get-output-string` gives the word and
empties the port for the next one.
```

```solution
(define (text->words text)
  (let ([in (open-input-string text)]
        [word (open-output-string)])
    (let loop ([words '()] [in-word? #f])
      (let ([c (read-char in)])
        (cond
          [(eof-object? c)
           (reverse (if in-word? (cons (get-output-string word) words) words))]
          [(char-whitespace? c)
           (if in-word?
               (loop (cons (get-output-string word) words) #f)
               (loop words #f))]
          [else
           (write-char c word)
           (loop words #t)])))))
```

```check
(is (equal? '("the" "quick" "fox") (text->words "  the quick\n  fox ")))
(is (equal? '("one") (text->words "one")))
(is (equal? '("a" "b" "c") (text->words "a\tb c")))
(is (equal? '() (text->words "")))
(is (equal? '() (text->words "  \n ")))
```

## Exercise: Fix the settings printer

`format-settings` takes an association list of settings and returns a
string with one line for each pair: the key printed by `display`, then
` = `, then the value printed by `write`, then a newline. So the settings
`((name . "Ada") (age . 36))` give `name = "Ada"`, then `age = 36`, each on
its own line. The code below has two bugs. Find them and fix them.

```fix
(define (format-settings settings)
  (let ([out (open-output-string)])
    (for-each (lambda (pair)
                (display (car pair) out)
                (display " = " out)
                (display (cdr pair) out)
                (newline))
              settings)
    (get-output-string out)))
```

```hint
Look at how each value is printed, and at where each newline goes. A
printing procedure without a port prints to the current output port.
```

```solution
(define (format-settings settings)
  (let ([out (open-output-string)])
    (for-each (lambda (pair)
                (display (car pair) out)
                (display " = " out)
                (write (cdr pair) out)
                (newline out))
              settings)
    (get-output-string out)))
```

```check
(is (string=? "name = \"Ada\"\nage = 36\n" (format-settings '((name . "Ada") (age . 36)))))
(is (string=? "initial = #\\A\n" (format-settings '((initial . #\A)))))
(is (string=? "mode = dark\n" (format-settings '((mode . dark)))))
(is (string=? "" (format-settings '())))
```

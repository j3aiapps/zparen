---
title: Characters, strings and symbols
level: intermediate
reading: TSPL4, sections 6.7, 6.8 and 6.11
---
Scheme has three kinds of object for text. A **character** is one letter,
digit or other mark. A **string** is a sequence of characters that you can
index. A **symbol** is a name: two symbols with the same spelling are the
same object. This lesson shows how to take text apart, change it, and build
it again.

### Characters

A character is written `#\` and then the character: `#\a`, `#\Z`, `#\7`. A
few have names, such as `#\space` and `#\newline`. Predicates tell you what
kind of character you have, and `char-upcase` and `char-downcase` change its
case.

```scheme
(list (char-alphabetic? #\a) (char-numeric? #\7) (char-whitespace? #\space)
      (char-upcase #\a) (char-downcase #\Q))
```

Each character has a number, its Unicode code point. `char->integer` and
`integer->char` convert between the two. The letters a to z have numbers in
order, so arithmetic on the numbers moves through the alphabet.

```scheme
(list (char->integer #\a) (char->integer #\b) (integer->char 122))
```

Compare characters with `char=?`, `char<?`, `char<=?`, `char>?` and
`char>=?`. `char-ci=?` ignores case.

```scheme
(list (char=? #\a #\a) (char<? #\a #\b) (char<=? #\a #\m #\z) (char-ci=? #\a #\A))
```

### Strings

`string-length` gives the number of characters, and `string-ref` gives the
character at an index. Indexes start at 0. `(substring s start end)` copies
the characters from `start` up to, but not including, `end`.

```scheme
(define greeting "hello, world")
(list (string-length greeting) (string-ref greeting 0) (substring greeting 7 12))
```

`string-append` joins strings into a new string. `string-upcase` and
`string-downcase` change the case of every character. None of them change
the strings you give them.

```scheme
(list (string-append "snow" "ball") (string-upcase greeting) greeting)
```

### Comparing strings

Compare strings with `string=?`, not `eq?`. Two strings with the same
characters can be two different objects, and `eq?` asks whether they are one
object. `string<?` compares in dictionary order, one character at a time.
The `-ci` versions, such as `string-ci=?`, ignore case.

```scheme
(list (string=? "apple" "apple") (string<? "apple" "apricot") (string-ci=? "Apple" "APPLE"))
```

`equal?` also works on strings. It is true when the characters are the same.

### Strings as lists

`string->list` turns a string into a list of its characters, and
`list->string` turns a list of characters back into a string. Between the
two, the list procedures from earlier lessons do the work. Here `filter`
keeps the characters that pass a test.

```scheme
(list->string (filter char-alphabetic? (string->list "r2-d2 and c-3po")))
```

```scheme
(list->string (reverse (string->list "stressed")))
```

### Building strings

`(string #\o #\k)` makes a string of the characters you give it, and
`(make-string 3 #\-)` repeats one character. `number->string` and
`string->number` convert numbers.

```scheme
(list (string #\o #\k) (make-string 3 #\-) (number->string 42) (string->number "17"))
```

To join a list of strings, `apply` `string-append` to it. `apply` calls a
procedure with the elements of a list as its arguments.

```scheme
(apply string-append (map (lambda (w) (string-append w "! ")) '("hip" "hip" "hooray")))
```

### Symbols

`symbol->string` gives a symbol's spelling, and `string->symbol` gives the
symbol with a spelling. Scheme keeps one symbol for each spelling, so `eq?`
compares symbols correctly, and fast. That is why programs use symbols, not
strings, for names and tags. Case matters: `'Apple` and `'apple` are two
symbols.

```scheme
(list (symbol->string 'apple) (string->symbol "pear")
      (eq? 'apple (string->symbol "apple")) (eq? 'Apple 'apple))
```

`string->symbol` makes a symbol from any string, even one with a space.
Chez writes such a symbol with an escape for the space: `hello\x20;world`.

```scheme
(string->symbol "hello world")
```

## Exercise: Capitalize a word

Define `(capitalize-word word)`. It returns a new string: the first character
of `word` in upper case, and the others in lower case. An empty string gives
an empty string.

```stub
(define (capitalize-word word)
  (not-written-yet 'capitalize-word))
```

```hint
Take the first character with `string-ref` and make it a string with
`string`. Take the others with `substring`, from 1 to the length. Join the
two with `string-append`. Test for `""` first, because an empty string has
no character 0.
```

```solution
(define (capitalize-word word)
  (if (string=? word "")
      ""
      (string-append (string (char-upcase (string-ref word 0)))
                     (string-downcase (substring word 1 (string-length word))))))
```

```check
(is (string=? "Hello" (capitalize-word "hello")))
(is (string=? "World" (capitalize-word "wORLD")))
(is (string=? "A" (capitalize-word "a")))
(is (string=? "" (capitalize-word "")))
```

## Exercise: Caesar shift

Define `(caesar-shift text n)`. It returns `text` with each lower-case letter
from a to z moved `n` places along the alphabet. After z it goes on from a,
so `(caesar-shift "xyz" 3)` is `"abc"`. `n` can be negative. Leave every
other character as it is.

```stub
(define (caesar-shift text n)
  (not-written-yet 'caesar-shift))
```

```hint
Map a procedure over `(string->list text)`. For a letter, find its place
from 0 to 25 by subtracting `(char->integer #\a)`, add `n`, and take
`modulo` 26. `modulo` gives a result from 0 to 25 even for a negative
number. Add `(char->integer #\a)` back and use `integer->char`.
```

```solution
(define (caesar-shift text n)
  (list->string
   (map (lambda (c)
          (if (and (char>=? c #\a) (char<=? c #\z))
              (integer->char (+ (char->integer #\a)
                                (modulo (+ (- (char->integer c) (char->integer #\a)) n) 26)))
              c))
        (string->list text))))
```

```check
(is (string=? "def" (caesar-shift "abc" 3)))
(is (string=? "abc" (caesar-shift "xyz" 3)))
(is (string=? "zab" (caesar-shift "abc" -1)))
(is (string=? "Aef, 9!" (caesar-shift "Abc, 9!" 3)))
(is (string=? "hello, world" (caesar-shift (caesar-shift "hello, world" 5) 21)))
```

## Exercise: A palindrome phrase

Define `(palindrome-phrase? text)`. It is true when the letters of `text`
read the same forwards and backwards. Ignore case, and ignore every
character that is not a letter.

```stub
(define (palindrome-phrase? text)
  (not-written-yet 'palindrome-phrase?))
```

```hint
Make a list of the letters only, each in lower case, with `filter` and
`map`. Then compare that list with its `reverse` by `equal?`.
```

```solution
(define (palindrome-phrase? text)
  (let ([letters (map char-downcase (filter char-alphabetic? (string->list text)))])
    (equal? letters (reverse letters))))
```

```check
(is (palindrome-phrase? "racecar"))
(is (palindrome-phrase? "A man, a plan, a canal: Panama!"))
(is (palindrome-phrase? "Step on no pets"))
(is (palindrome-phrase? ""))
(is-false (palindrome-phrase? "hello"))
(is-false (palindrome-phrase? "ab, BA c"))
```

## Exercise: Join symbols

Define `(join-symbols syms separator)`. `syms` is a list of one or more
symbols, and `separator` is a string. It returns the symbol whose name is the
names of `syms`, in order, with `separator` between each two. So
`(join-symbols '(make point) "-")` is the symbol `make-point`.

```stub
(define (join-symbols syms separator)
  (not-written-yet 'join-symbols))
```

```hint
Start with the name of the first symbol. `fold-left` over the others, and
each time append the separator and the next name. Turn the result into a
symbol with `string->symbol`.
```

```solution
(define (join-symbols syms separator)
  (string->symbol
   (fold-left (lambda (text sym) (string-append text separator (symbol->string sym)))
              (symbol->string (car syms))
              (cdr syms))))
```

```check
(is (eq? 'make-point (join-symbols '(make point) "-")))
(is (eq? 'a.b.c (join-symbols '(a b c) ".")))
(is (eq? 'solo (join-symbols '(solo) "-")))
(is (eq? 'xy (join-symbols '(x y) "")))
```

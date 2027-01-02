;;;; What ZParen's helpers need from the Lisp they run in, beyond the standard
;;;; and what Swank offers: locks, wrapped functions and the debugger's frames.
;;;; SBCL has all of it. Clozure CL and ECL get the nearest they have.

(defpackage #:zparen-lisp
  (:use #:cl)
  (:export #:make-lock #:with-recursive-lock #:holding-lock-p #:grab-lock #:release-lock
           #:wrapped-p #:wrap-function #:with-timeout #:current-pid #:end-thread #:spawn #:quit
           #:enable-debugger #:wait-for-end-of-input #:calling-debugger-with
           #:in-debugger-p #:frame-name #:frame-file #:frame-argument-names #:frame-stale-p
           #:first-frame-name #:function-arguments))

(in-package #:zparen-lisp)

;;; Locks

(defun make-lock (name)
  #+sbcl (sb-thread:make-mutex :name name)
  #+ccl (ccl:make-lock name)
  #+ecl (mp:make-lock :name name :recursive t))

(defun holding-lock-p (lock)
  #+sbcl (sb-thread:holding-mutex-p lock)
  #+ccl (eq (ccl::%%lock-owner lock) ccl:*current-process*)
  #+ecl (mp:holding-lock-p lock))

(defun grab-lock (lock)
  #+sbcl (sb-thread:grab-mutex lock)
  #+ccl (ccl:grab-lock lock)
  #+ecl (mp:get-lock lock))

(defun release-lock (lock)
  #+sbcl (sb-thread:release-mutex lock)
  #+ccl (ccl:release-lock lock)
  #+ecl (mp:giveup-lock lock))

(defmacro with-recursive-lock ((lock) &body body)
  "Runs BODY holding LOCK. A thread that has it already does not take it again,
so one RELEASE-LOCK always frees it."
  #+sbcl `(sb-thread:with-recursive-lock (,lock) ,@body)
  #-sbcl `(call-with-recursive-lock ,lock (lambda () ,@body)))

#-sbcl
(defun call-with-recursive-lock (lock function)
  (if (holding-lock-p lock)
      (funcall function)
      (progn
        (grab-lock lock)
        (unwind-protect (funcall function)
          (when (holding-lock-p lock) (release-lock lock))))))

;;; Wrapped functions

#-sbcl
(defvar *wrapped* '() "The (NAME . TAG) of each wrapper in place.")

(defun wrapped-p (name tag)
  #+sbcl (sb-int:encapsulated-p name tag)
  #-sbcl (and (member (cons name tag) *wrapped* :test #'equal) t))

(defun wrap-function (name tag wrapper)
  "Has calls of the function NAME call WRAPPER with that function and the
arguments. A second wrapper with another TAG goes around the first."
  #+sbcl (sb-int:encapsulate name tag wrapper)
  #-sbcl
  (progn
    (let ((function (fdefinition name)))
      (if (typep function 'generic-function)
          (wrap-generic-function function name wrapper)
          (setf (fdefinition name) (lambda (&rest arguments) (apply wrapper function arguments)))))
    (push (cons name tag) *wrapped*)))

#-sbcl
(defun wrap-generic-function (function name wrapper)
  "A generic function stays one, as code that loads later can add methods to it.
The function can have an :AROUND method for T itself, as ASDF:OPERATE has, which
must stay. So the wrapper goes before it, in methods for the classes that the
first argument can have: an object or its name."
  (let* ((lambda-list (swank-mop:generic-function-lambda-list function))
         (end (position-if (lambda (x) (member x lambda-list-keywords)) lambda-list))
         (required (loop for nil in (subseq lambda-list 0 end) for i from 0 collect (intern (format nil "ARG~d" i) :zparen-lisp))))
    (dolist (class '(standard-object symbol string))
      (eval `(defmethod ,name :around ((,(first required) ,class) ,@(rest required) ,@(when end '(&rest more)))
               (apply ,wrapper (lambda (&rest arguments) (apply #'call-next-method arguments))
                      ,@required ,(if end 'more nil)))))))

;;; Threads and the process

(defmacro with-timeout (seconds &body body)
  "Runs BODY, which signals an error when it takes longer than SECONDS."
  #+sbcl `(sb-ext:with-timeout ,seconds ,@body)
  #-sbcl `(call-with-timeout ,seconds (lambda () ,@body)))

#-sbcl
(defun call-with-timeout (seconds function)
  (let ((thread (swank/backend:current-thread))
        (lock (make-lock "zparen timeout"))
        (done nil)
        (late (list nil)))
    (when (eq (catch late
                (swank/backend:spawn
                 (lambda ()
                   (sleep seconds)
                   (with-recursive-lock (lock)
                     (unless done
                       (swank/backend:interrupt-thread thread (lambda () (unless done (throw late late)))))))
                 :name "zparen timeout")
                (return-from call-with-timeout
                  (unwind-protect (funcall function)
                    (with-recursive-lock (lock) (setf done t)))))
              late)
      (error "It took longer than ~a seconds." seconds))))

(defun current-pid ()
  #+sbcl (sb-posix:getpid)
  #-sbcl (swank/backend:getpid))

(defun end-thread (thread)
  #+sbcl (sb-thread:terminate-thread thread)
  #-sbcl (swank/backend:kill-thread thread))

(defun spawn (function name)
  #+sbcl (sb-thread:make-thread function :name name)
  #-sbcl (swank/backend:spawn function :name name))

(defun quit ()
  "Ends the process at once, whatever its threads do."
  #+sbcl (sb-ext:exit :abort t)
  #+ccl (ccl::external-call "_exit" :int 0 :void)
  #+ecl (ext:quit 0 nil))

(defun enable-debugger ()
  #+sbcl (sb-ext:enable-debugger)
  ;; Clozure CL started with --batch ends at an error rather than ask its debugger hook.
  #+ccl (setf ccl::*batch-flag* nil)
  nil)

(defun wait-for-end-of-input ()
  "Returns when ZParen's end of our standard input closes. Swank rebinds
*STANDARD-INPUT*, so this reads the process's own."
  (let ((in #+sbcl sb-sys:*stdin* #+ccl ccl::*stdin* #+ecl ext:+process-standard-input+))
    (loop while (read-char in nil nil))))

;;; The debugger

(defun calling-debugger-with (around function)
  "Calls FUNCTION. When it opens the debugger, AROUND is called with a function
that does that."
  #+sbcl
  (let* ((outer (or sb-ext:*invoke-debugger-hook* *debugger-hook*))
         (sb-ext:*invoke-debugger-hook*
           (lambda (condition hook)
             (when outer
               (funcall around
                        (lambda ()
                          ;; Swank's hook declines while *DEBUGGER-HOOK* is set, leaving SBCL
                          ;; to call that next, after this returns; so it is called here.
                          (funcall outer condition hook)
                          (let ((next *debugger-hook*))
                            (when next
                              (let ((*debugger-hook* nil))
                                (funcall next condition next))))))))))
    (funcall function))
  #-sbcl
  (let* ((outer *debugger-hook*)
         (hook (and outer (lambda (condition hook)
                            (declare (ignore hook))
                            (funcall around (lambda () (funcall outer condition outer))))))
         (*debugger-hook* hook)
         #+ccl (ccl:*break-hook* (or hook ccl:*break-hook*))
         #+ecl (ext:*invoke-debugger-hook* (or hook ext:*invoke-debugger-hook*)))
    (funcall function)))

(defun in-debugger-p ()
  "Whether this thread is in the debugger, so that its frames can be asked for."
  #+sbcl (boundp 'swank/sbcl::*sldb-stack-top*)
  #+ccl (and ccl:*top-error-frame* t)
  #+ecl (and swank/ecl::*backtrace* t))

;; FRAME is one that SWANK/BACKEND:COMPUTE-BACKTRACE returned, and INDEX its place there.

(defun frame-name (frame)
  "The name of the function FRAME runs: a symbol or a list, or NIL."
  (ignore-errors
   #+sbcl (sb-di:debug-fun-name (sb-di:frame-debug-fun frame))
   #+ccl (ccl:function-name (ccl:frame-function (second frame) (third frame)))
   #+ecl (swank/ecl::frame-name frame)))

(defun frame-file (frame index)
  "The source file of the code FRAME runs, or NIL."
  (declare (ignorable frame index))
  (ignore-errors
   #+sbcl
   (sb-di:debug-source-namestring (sb-di:code-location-debug-source (sb-di:frame-code-location frame)))
   #-sbcl
   (let ((location (swank/backend:frame-source-location index)))
     (and (eq (first location) :location) (eq (first (second location)) :file)
          (second (second location))))))

(defun frame-argument-names (frame)
  "The names of the variables that hold FRAME's arguments, in lower case."
  (ignore-errors
   #+sbcl
   (loop for arg in (sb-di:debug-fun-lambda-list (sb-di:frame-debug-fun frame))
         for var = (cond ((typep arg 'sb-di:debug-var) arg)
                         ((and (consp arg) (typep (car (last arg)) 'sb-di:debug-var)) (car (last arg))))
         when var collect (string-downcase (symbol-name (sb-di:debug-var-symbol var))))
   #-sbcl
   (let ((arglist (function-arguments (frame-name frame))))
     (loop for arg in (if (listp arglist) arglist '())
           for name = (if (consp arg) (first arg) arg)
           unless (member name lambda-list-keywords)
             collect (string-downcase (symbol-name name))))))

(defun frame-stale-p (frame symbol)
  "Whether SYMBOL's function was defined again after FRAME started."
  (declare (ignorable frame symbol))
  #+sbcl
  (and (not (sb-int:encapsulated-p symbol 'trace))
       (let ((running (sb-di:debug-fun-fun (sb-di:frame-debug-fun frame)))
             (current (fdefinition symbol)))
         (when (sb-kernel:closurep current) (setf current (sb-kernel:%closure-fun current)))
         (and running (functionp current) (not (typep current 'generic-function))
              (not (eq (sb-kernel:fun-code-header running) (sb-kernel:fun-code-header current))))))
  #+ccl
  (let ((running (ccl:frame-function (second frame) (third frame))))
    (and (functionp running) (eq (ccl:function-name running) symbol)
         (not (typep (fdefinition symbol) 'generic-function))
         (not (eq running (fdefinition symbol)))))
  #+ecl nil)

(defun first-frame-name ()
  "The name of the function that signaled the condition being handled."
  #+sbcl
  (block frame
    (sb-debug:map-backtrace (lambda (frame) (return-from frame (sb-di:debug-fun-name (sb-di:frame-debug-fun frame))))))
  #-sbcl nil)

(defun function-arguments (name)
  "The lambda list of the function NAME, or NIL."
  #+sbcl (sb-introspect:function-lambda-list name)
  #-sbcl (let ((arglist (swank/backend:arglist name))) (if (listp arglist) arglist nil)))

;;; Source places. Clozure CL and ECL count a compiled file's bytes, and ECL
;;; gives the end of the form before. ZParen counts characters, to the form itself.

#-sbcl
(defun character-place (file position snippet)
  "The 1-based character place in FILE that the 1-based POSITION means. Code
compiled from the editor has places in characters already, which nothing but
the text there tells: SNIPPET, or the start of a line's form."
  (let* ((octets (with-open-file (s file :external-format :latin-1)
                   (let* ((text (make-string (file-length s))) (end (read-sequence text s)))
                     (subseq text 0 end))))
         (size (length octets))
         (from (1- position))
         (start (and snippet (subseq snippet 0 (position-if (lambda (ch) (or (char= ch #\Newline) (> (char-code ch) 127))) snippet)))))
    (labels ((inner-p (i) (= (logand (char-code (char octets i)) #xC0) #x80)) ; in the middle of a UTF-8 character
             (byte-place (characters)
               (loop for i from 0 below size
                     unless (inner-p i) do (when (zerop characters) (return i)) (decf characters)
                     finally (return size)))
             (characters-before (byte) (loop for i from 0 below (min byte size) count (not (inner-p i))))
             (here-p (byte)
               (if start
                   (let ((end (+ byte (length start)))) (and (<= end size) (string= start octets :start2 byte :end2 end)))
                   (and (< byte size) (char= (char octets byte) #\()
                        (or (zerop byte) (char= (char octets (1- byte)) #\Newline)))))
             (skip-space (i)
               (loop
                 (cond ((>= i size) (return i))
                       ((member (char octets i) '(#\Space #\Tab #\Newline #\Return #\Page)) (incf i))
                       ((char= (char octets i) #\;) (setf i (or (position #\Newline octets :start i) size)))
                       ((and (< (1+ i) size) (string= "#|" octets :start2 i :end2 (+ i 2)))
                        (setf i (let ((end (search "|#" octets :start2 i))) (if end (+ end 2) size))))
                       (t (return i))))))
      (cond ((here-p (byte-place from)) position)
            (snippet (if (here-p from) (1+ (characters-before from)) position))
            (t (1+ (characters-before (skip-space from))))))))

#-sbcl
(wrap-function 'swank/backend:make-location 'characters
               (lambda (make buffer position &optional hints)
                 (when (and (eq (first buffer) :file) (eq (first position) :position))
                   (setf position (list :position (or (ignore-errors
                                                       (character-place (second buffer) (second position)
                                                                        (and (eq (first hints) :snippet) (second hints))))
                                                      (second position)))))
                 (funcall make buffer position hints)))

;;; What Swank's side for ECL does not have, or has in a form that is hard to read

#+ecl
(defun frame-variables (index)
  "The variables of frame INDEX, as (SYMBOL . VALUE) or (STRING . VALUE) conses."
  ;; The environment of a frame of ECL's own can be no environment at all.
  (loop for (name . value) in (handler-case (nth-value 2 (swank/ecl::frame-decode-env (elt swank/ecl::*backtrace* index)))
                                (serious-condition () '()))
        for colon = (and (stringp name) (position #\: name))
        for package = (and colon (find-package (subseq name 0 colon)))
        collect (cons (or (and package (find-symbol (string-left-trim ":" (subseq name colon)) package)) name) value)))

#+ecl
(progn
  (swank/backend:defimplementation swank/backend:frame-locals (index)
    (loop for (name . value) in (frame-variables index) collect (list :name name :id 0 :value value)))

  (swank/backend:defimplementation swank/backend:frame-var-value (index variable)
    (cdr (elt (frame-variables index) variable)))

  (swank/backend:defimplementation swank/backend:eval-in-frame (form index)
    ;; ECL can evaluate in the environment of interpreted code only.
    (let ((variables (remove-if-not (lambda (v) (and v (symbolp v) (not (constantp v))))
                                    (remove-duplicates (frame-variables index) :key #'car :from-end t) :key #'car)))
      (eval `(let ,(loop for (name . value) in variables collect `(,name ',value))
               (declare (ignorable ,@(mapcar #'car variables)))
               ,form))))

  (swank/backend:defimplementation swank/backend:print-frame (frame stream)
    (let* ((index (position frame swank/ecl::*backtrace*))
           (variables (and index (frame-variables index)))
           (known (loop for name in (frame-argument-names frame)
                        for variable = (find name variables :key #'car :test #'string-equal)
                        while variable collect (cdr variable))))
      (if known
          (format stream "(~s~{ ~s~})" (frame-name frame) known)
          (format stream "~a" (first frame)))))

  (defun debugger-frames ()
    "How many frames at the top of the backtrace belong to the debugger: those
above SWANK-DEBUGGER-HOOK, which the backtrace leaves out."
    (loop with count = 0
          for i from (1- si::*ihs-top*) downto 0
          for function = (si::ihs-fun i)
          do (cond ((eq function 'swank:swank-debugger-hook) (return count))
                   ((not (swank/ecl::is-ignorable-fun-p (list function nil nil))) (incf count)))
          finally (return 0)))

  (let ((call (get 'swank/backend:call-with-debugging-environment 'swank/backend::implementation)))
    (setf (get 'swank/backend:call-with-debugging-environment 'swank/backend::implementation)
          (lambda (function)
            (funcall call (lambda ()
                            ;; The bottom entry has no function, and reading the rest of it ends the thread.
                            (let ((swank/ecl::*backtrace* (remove nil (nthcdr (debugger-frames) swank/ecl::*backtrace*) :key #'first)))
                              (funcall function)))))))

  ;; A compiler message says its file, place and form before what is wrong, after a "!" or "**".
  (wrap-function 'swank/ecl::signal-compiler-condition 'message
                 (lambda (signal &rest arguments &key message &allow-other-keys)
                   (let ((mark (or (search "  ! " message) (search "  ** " message))))
                     (when mark
                       (setf arguments (list* :message (string-left-trim " !*" (subseq message mark)) arguments))))
                   (apply signal arguments))))

;;;; Loads Swank, its contribs and the zparen helpers into a Lisp other than
;;;; SBCL, whose image build-core.lisp makes. These start by loading fasls.
;;;; Env: ZPAREN_SWANK_DIR, ZPAREN_LISP_DIR, ZPAREN_FASL_DIR, and ZPAREN_COMPILE,
;;;; which is set in the one process that makes the fasls.

;;;; ZPAREN_ASDF can name a newer ASDF than the one this Lisp comes with.

(defpackage #:zparen-boot (:use #:cl))
(in-package #:zparen-boot)

;; ECL comes with an old ASDF, which breaks when it loads a newer one over
;; itself, as it does by itself once it finds one. So a newer one loads first.
(defun load-asdf ()
  #+ecl
  (flet ((env (name) (let ((value (ext:getenv name))) (and value (plusp (length value)) value))))
    (let ((newer (env "ZPAREN_ASDF"))
          (fasl (concatenate 'string (env "ZPAREN_FASL_DIR") "asdf.fas")))
      (when (and newer (env "ZPAREN_COMPILE"))
        (let ((*error-output* (make-broadcast-stream)))
          (compile-file newer :output-file fasl :verbose nil :print nil)))
      (when (probe-file fasl)
        (load fasl :verbose nil))))
  (require :asdf)
  #+ecl
  (dolist (name '("asdf" "uiop"))
    (funcall (or (find-symbol "REGISTER-IMMUTABLE-SYSTEM" "ASDF") (find-symbol "REGISTER-IMMUTABLE-SYSTEM" "ASDF/FIND-SYSTEM") #'identity) name)))
(load-asdf)

(defvar *compile* (uiop:getenvp "ZPAREN_COMPILE"))

(defun env-dir (name) (uiop:ensure-directory-pathname (uiop:getenv name)))

(defun load-helper (name)
  (let ((source (merge-pathnames (concatenate 'string name ".lisp") (env-dir "ZPAREN_LISP_DIR")))
        (fasl (make-pathname :name name :type (pathname-type (compile-file-pathname "x.lisp"))
                             :defaults (env-dir "ZPAREN_FASL_DIR"))))
    (when *compile*
      ;; A warning, such as for a name another file defines, does not stop the load.
      (unless (compile-file source :output-file fasl :verbose nil :print nil)
        (error "~a did not compile." source)))
    (load fasl :verbose nil)))

(defun boot ()
  (load (merge-pathnames "swank-loader.lisp" (env-dir "ZPAREN_SWANK_DIR")) :verbose nil)
  (setf (symbol-value (find-symbol "*FASL-DIRECTORY*" "SWANK-LOADER")) (env-dir "ZPAREN_FASL_DIR"))
  ;; The folder is named for the files' content, so what is in it is current whatever
  ;; the dates say, and two sessions never write one fasl.
  (unless *compile*
    (setf (fdefinition (find-symbol "FILE-NEWER-P" "SWANK-LOADER")) (constantly nil)))
  (uiop:symbol-call :swank-loader :init :load-contribs nil :setup t :quiet t)
  (uiop:symbol-call :swank :swank-require
                    '(:swank-repl :swank-fuzzy :swank-arglists :swank-c-p-c
                      :swank-fancy-inspector :swank-presentations :swank-asdf
                      :swank-package-fu :swank-macrostep :swank-trace-dialog :swank-mrepl))
  (mapc #'load-helper '("portable" "zparen" "tools" "tests" "plugins" "debugger")))

(handler-bind ((error (lambda (c)
                        (format t "~&ZParen could not start in ~a ~a: ~a~%" (lisp-implementation-type) (lisp-implementation-version) c)
                        (finish-output)
                        (uiop:quit 1 nil))))
  (boot)
  (when *compile*
    (format t "~&ZPAREN-BUILT~%")
    (finish-output)
    (uiop:quit 0)))

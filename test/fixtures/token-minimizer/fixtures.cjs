/* One fixture per language family.
   drop: text that must be gone (comments)
   keep: text that must survive byte-for-byte (strings, directives, look-alikes)
   run:  how to execute it; the test compares stdout before vs after minimizing
   detect: expected auto-detection from content alone */
module.exports = [
{ id: 'javascript', lang: 'c', file: 'app.js', detect: 'c', run: 'node',
  src: `#!/usr/bin/env node
// leading comment
/* block
   comment */
const url = "http://example.com/a//b"; // trailing
const re = /\\/\\/not-a-comment/g;       /* inline */
const tpl = \`line1
    # keep // this
    line3\`;
const s = 'it\\'s /* not */ a comment';
function f(a, b) {
    /** jsdoc */
    return a / b / 2; // division
}
// eslint-disable-next-line no-console
console.log(url, re.source, tpl, s, f(8, 2), 10 / 5);
`,
  drop: ['leading comment', 'block', 'trailing', 'inline', 'jsdoc', 'division'],
  keep: ['http://example.com/a//b', '/\\/\\/not-a-comment/g', '    # keep // this\n    line3', '/* not */', 'eslint-disable-next-line', '#!/usr/bin/env node'] },

{ id: 'typescript', lang: 'c', file: 'svc.ts', run: 'tsc',
  src: `// service
interface User { id: string; /* id */ name: string }
export const greet = (u: User): string => \`hi \${u.name} // not\`; // end
const r: RegExp = /a\\/b/; // regex
console.log(greet({ id: "1", name: "x" }), r.source);
`,
  drop: ['// service', '/* id */', '// end', '// regex'], keep: ['`hi ${u.name} // not`', '/a\\/b/'] },

{ id: 'c', lang: 'c', file: 'main.c', detect: 'c', run: 'c',
  src: `#include <stdio.h>
// line
/* block */
int main(void) {
    char c = '/'; char d = '"';
    const char *s = "/* not */ // nope";
    int x = 10 /* inline */ / 2;
    printf("%c%c %s %d\\n", c, d, s, x); // end
    return 0;
}
`,
  drop: ['// line', '/* block */', '/* inline */', '// end'], keep: ['#include <stdio.h>', '"/* not */ // nope"', "'/'", "'\"'"] },

{ id: 'cpp', lang: 'c', file: 'raw.cpp', run: 'cpp',
  src: `#include <iostream>
// comment
int main() {
    auto r = R"delim(raw // "string" /* x */)delim"; // trailing
    std::cout << r << std::endl;
}
`,
  drop: ['// comment', '// trailing'], keep: ['R"delim(raw // "string" /* x */)delim"'] },

{ id: 'java', lang: 'c', file: 'Main.java', detect: 'c', run: 'java',
  src: `public class Main {
    // comment
    public static void main(String[] args) {
        String t = """
            text block // keep
            """;
        char q = '\\'';
        System.out.println("http://a.b " + t.strip() + q); /* end */
    }
}
`,
  drop: ['// comment', '/* end */'], keep: ['text block // keep', '"http://a.b "', "'\\''"] },

{ id: 'csharp', lang: 'c', file: 'Program.cs',
  src: `// comment
var p = @"C:\\dir\\" + "// x"; /* block */
var q = $@"{p} // keep ""quoted""";
#region Setup
Console.WriteLine(q); // end
#endregion
`,
  drop: ['// comment', '/* block */', '// end'], keep: ['@"C:\\dir\\"', '"// x"', '$@"{p} // keep ""quoted"""', '#region Setup'] },

{ id: 'go', lang: 'c', file: 'main.go', detect: 'c', run: 'go',
  src: `package main

import "fmt" // trailing

/* block */
func main() {
	// comment
	s := \`raw // string
	# keep\`
	fmt.Println("a//b", s, 7/2) // end
}
`,
  drop: ['// trailing', '/* block */', '// comment', '// end'], keep: ['`raw // string\n\t# keep`', '"a//b"'] },

{ id: 'go-directive', lang: 'c', file: 'b.go',
  src: `//go:build linux
// Package b does things.
package b
`, drop: ['Package b does things'], keep: ['//go:build linux'] },

{ id: 'jsonc', lang: 'c', file: 'settings.jsonc',
  src: `{
  // editor settings
  "url": "https://x.y/z", /* inline */
  "glob": "**/*.ts"
}
`, drop: ['editor settings', 'inline'], keep: ['"https://x.y/z"', '"**/*.ts"'] },

{ id: 'rust', lang: 'rust', file: 'main.rs', detect: 'rust', run: 'rust',
  src: `// comment
/* outer /* nested */ still comment */
fn longest<'a>(x: &'a str, y: &'a str) -> &'a str { if x.len() > y.len() { x } else { y } } // lifetimes
fn main() {
    let c = '"'; // char quote
    let r = r#"raw "// not" comment"#;
    let s = "multi
    line // keep";
    println!("{} {} {} {}", longest("ab", "c"), c, r, s); /* end */
}
`,
  drop: ['// comment', 'still comment', '// lifetimes', '// char quote', '/* end */'], keep: ["<'a>", 'r#"raw "// not" comment"#', '"multi\n    line // keep"', "'\"'"] },

{ id: 'swift', lang: 'rust', file: 'a.swift',
  src: `import Foundation
// comment
let raw = #"a "// not" b"#
let multi = """
    // keep
    """
print(raw, multi) /* end */
`, drop: ['// comment', '/* end */'], keep: ['#"a "// not" b"#', '"""\n    // keep\n    """'] },

{ id: 'kotlin', lang: 'rust', file: 'a.kt',
  src: `fun main() {
    /* a /* nested */ b */
    val s = "url: http://x" // c
    println(s)
}
`, drop: ['nested', '// c'], keep: ['"url: http://x"'] },

{ id: 'php', lang: 'php', file: 'index.php', detect: 'php', run: 'php',
  src: `<?php
// line
# hash
#[Attribute]
class A {}
/* block */
$s = "a // b # c";
$h = <<<EOT
  // in heredoc
EOT;
echo $s, $h, "\\n"; // end
`,
  drop: ['// line', '# hash', '/* block */', '// end'], keep: ['#[Attribute]', '"a // b # c"', '  // in heredoc'] },

{ id: 'css', lang: 'css', file: 'site.css', detect: 'css',
  src: `/* header */
a {
  background: url(//cdn.example.com/x.png);
  content: "/* keep */";
} /* trailing */
`, drop: ['header', 'trailing'], keep: ['url(//cdn.example.com/x.png)', '"/* keep */"'] },

{ id: 'scss', lang: 'scss', file: 'a.scss', detect: 'scss',
  src: `$brand: #e8251a; // brand colour
.btn {
  background: url(//cdn.x/y.png);
  &:hover { color: $brand; } /* hover */
}
`, drop: ['brand colour', 'hover */'], keep: ['url(//cdn.x/y.png)', '$brand: #e8251a;'] },

{ id: 'html', lang: 'html', file: 'index.html', detect: 'html',
  src: `<!doctype html>
<!-- comment -->
<html><head><style>/* css comment */ p{color:red}</style>
<script>
// js comment
const u = "<!-- not -->";
</script></head>
<body><pre>
  keep   spacing
</pre><!--[if IE]>ie<![endif]--></body></html>
`,
  drop: ['<!-- comment -->', 'css comment', 'js comment'], keep: ['"<!-- not -->"', '  keep   spacing', '<!--[if IE]>'] },

{ id: 'python', lang: 'py', file: 'area.py', detect: 'py', run: 'python',
  src: `#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Module docstring."""
import os  # trailing


def area(r):
    """Compute area.

    Long docstring.
    """
    # comment line
    msg = "a # not comment"
    sql = """SELECT *
        FROM t  -- keep
            WHERE x = 1"""
    d = {
        'k':
        """dict value"""
    }
    return 3.14 * r * r, msg, sql, d  # type: ignore


class K:
    """Class doc."""
    def m(self):
        return 'x#y'


print(area(2), K().m(), os.sep)
`,
  drop: ['# trailing', '# comment line'], dropMax: ['Module docstring', 'Compute area', 'Long docstring', 'Class doc'],
  keep: ['"a # not comment"', '"""SELECT *\n        FROM t  -- keep\n            WHERE x = 1"""', '"""dict value"""', '# type: ignore', '# -*- coding', '#!/usr/bin/env python3', "'x#y'"] },

{ id: 'bash', lang: 'sh', file: 'run.sh', detect: 'sh', run: 'bash',
  src: `#!/bin/bash
# comment
name="world # not comment"   # trailing
echo "hello $name" '# single'
set -- a b
n=$#
cat <<EOF
  # inside heredoc stays
EOF
arr=(a b c); echo "\${#arr[@]}" # count
url=http://x.y/#anchor
echo $url $n
`,
  drop: ['# comment', '# trailing', '# count'], keep: ['"world # not comment"', "'# single'", '$#', '  # inside heredoc stays', '${#arr[@]}', 'http://x.y/#anchor'] },

{ id: 'perl', lang: 'sh', file: 'a.pl', detect: 'sh', run: 'perl',
  src: `#!/usr/bin/perl
# comment
my $s = "x # y";  # trailing
my @a = (1,2,3);
print "$s $#a\\n";
`, drop: ['# comment', '# trailing'], keep: ['"x # y"', '$#a'] },

{ id: 'dockerfile', lang: 'sh', file: 'Dockerfile',
  src: `# syntax=docker/dockerfile:1
# base image
FROM node:20
RUN echo "#not-a-comment"   # install
`, drop: ['# base image', '# install'], keep: ['# syntax=docker/dockerfile:1', '"#not-a-comment"'] },

{ id: 'toml', lang: 'sh', file: 'Cargo.toml',
  src: `# package
[package]
name = "a#b" # inline
desc = '''
# literal
'''
`, drop: ['# package', '# inline'], keep: ['"a#b"', "'''\n# literal\n'''"] },

{ id: 'powershell', lang: 'ps', file: 'deploy.ps1', detect: 'ps',
  src: `# comment
<# block
   comment #>
$s = "a # b"  # trailing
$h = @"
# here-string
"@
Write-Host "$s \`"quoted # x\`"" $h
Get-ChildItem | Where-Object { $_.Length -eq 0 }
`, drop: ['# comment', 'block', '# trailing'], keep: ['"a # b"', '@"\n# here-string\n"@', '"$s `"quoted # x`""'] },

{ id: 'batch', lang: 'bat', file: 'build.bat', detect: 'bat',
  src: `@echo off
REM comment
:: comment2
rem lower
set REMOTE=1 & echo %REMOTE%
:label
`, drop: ['REM comment', ':: comment2', 'rem lower'], keep: ['@echo off', 'set REMOTE=1', ':label'] },

{ id: 'ruby', lang: 'ruby', file: 'a.rb', detect: 'ruby', run: 'ruby',
  src: `# comment
=begin
block comment
=end
def greet(name) # trailing
  s = "hi #{name} # not"
  t = <<~TXT
    # heredoc line
  TXT
  [s, t]
end
puts greet("bob").inspect
`, drop: ['# comment', 'block comment', '# trailing'], keep: ['"hi #{name} # not"', '    # heredoc line'] },

{ id: 'lua', lang: 'lua', file: 'a.lua', detect: 'lua',
  src: `-- line
--[[ block
comment ]]
--[==[ level ]==]
local s = "a -- b"
local l = [[long -- string]]
local function f(x)
  return x
end
print(f(s), l) -- end
`, drop: ['-- line', 'block', 'level', '-- end'], keep: ['"a -- b"', '[[long -- string]]'] },

{ id: 'julia', lang: 'julia', file: 'a.jl',
  src: `#= block #= nested =# still =#
x = [1 2 3]'   # transpose
c = '#'
println(x, c) # end
`, drop: ['block', 'still', '# transpose', '# end'], keep: ["[1 2 3]'", "'#'"] },

{ id: 'nim', lang: 'nim', file: 'a.nim',
  src: `#[ block #[ nested ]# ]#
let s = "#x" # c
echo s
`, drop: ['block', '# c'], keep: ['"#x"'] },

{ id: 'coffee', lang: 'coffee', file: 'a.coffee',
  src: `###
block
###
x = "#{y} # keep" # c
`, drop: ['block', '# c'], keep: ['"#{y} # keep"'] },

{ id: 'sql', lang: 'sql', file: 'q.sql', detect: 'sql', run: 'sqlite',
  src: `-- comment
/* block */
CREATE TABLE t (id INTEGER, note TEXT); -- trailing
INSERT INTO t VALUES (1, 'it''s -- not a comment'), (2, '/* y */');
SELECT id, note FROM t WHERE id > 0 /* inline */ ORDER BY id;
`, drop: ['-- comment', '/* block */', '-- trailing', '/* inline */'], keep: ["'it''s -- not a comment'", "'/* y */'"] },

{ id: 'postgres', lang: 'sql', file: 'f.sql',
  src: `CREATE FUNCTION f() RETURNS int AS $body$
  -- inside function body
  SELECT 1;
$body$ LANGUAGE sql; -- end
`, drop: ['-- end'], keep: ['-- inside function body'] },

{ id: 'yaml', lang: 'yaml', file: 'ci.yml', detect: 'yaml', run: 'yaml',
  src: `# comment
key: value # trailing
url: "http://x/#frag"
tag: a#b
script: |
  echo "hi"
  # this is content, not a comment
list:
    - one   # c
    - two
nested:
    deep:
        x: 1
`, drop: ['# comment', '# trailing', '# c'], keep: ['"http://x/#frag"', 'a#b', '  # this is content, not a comment'] },

{ id: 'ini', lang: 'ini', file: 'app.ini', detect: 'ini',
  src: `; comment
# comment2
[section]
key = value ; inline stays
url = http://x/#y
`, drop: ['; comment', '# comment2'], keep: ['value ; inline stays', 'http://x/#y'] },

{ id: 'terraform', lang: 'hcl', file: 'main.tf', detect: 'hcl',
  src: `# c
// c2
/* c3 */
resource "x" "y" {
  url  = "http://a/#b"
  text = <<EOT
  # keep
EOT
}
`, drop: ['# c\n', '// c2', '/* c3 */'], keep: ['"http://a/#b"', '  # keep'] },

{ id: 'nix', lang: 'nix', file: 'default.nix',
  src: `# c
{ a, b }: /* c2 */ a // b // { s = ''# keep''; }
`, drop: ['# c', '/* c2 */'], keep: ['a // b // {', "''# keep''"] },

{ id: 'makefile', lang: 'make', file: 'Makefile', run: 'make',
  src: `# comment
all: ## help
	@echo "a # b" # trailing
	@echo done
`, drop: ['# comment', '## help', '# trailing'], keep: ['\t@echo "a # b"', '\t@echo done'] },

{ id: 'haskell', lang: 'hs', file: 'Main.hs', detect: 'hs',
  src: `-- comment
{- block {- nested -} still -}
module Main where
(-->) :: Int -> Int -> Int
a --> b = a + b
main :: IO ()
main = do
  let x' = 'a'  -- char
      y = "-- not"
  print (1 --> 2, x', y)
`, drop: ['-- comment', 'still', '-- char'], keep: ['(-->)', 'a --> b', '1 --> 2', '"-- not"', "  let x' = 'a'\n      y"] },

{ id: 'ocaml', lang: 'ml', file: 'a.ml',
  src: `(* comment (* nested *) *)
let mul = ( * ) 2 3
let f = (*) 2
let s = "(* not *)"
`, drop: ['comment', 'nested'], keep: ['( * )', '(*) 2', '"(* not *)"'] },

{ id: 'lisp', lang: 'lisp', file: 'a.lisp', detect: 'lisp',
  src: `; comment
#| block |#
(defun f (x) ; trailing
  (format t "a ; b ~a" #\\;))
`, drop: ['; comment', 'block', '; trailing'], keep: ['"a ; b ~a"', '#\\;'] },

{ id: 'clojure', lang: 'lisp', file: 'a.clj',
  src: `(ns app.core) ; ns
(def s "x;y") ;; doc
(println s \\;)
`, drop: ['; ns', ';; doc'], keep: ['"x;y"', '\\;'] },

{ id: 'latex', lang: 'tex', file: 'paper.tex', detect: 'tex',
  src: `\\documentclass{article} % class
\\begin{document}
50\\% off % comment
\\end{document}
`, drop: ['% class', '% comment'], keep: ['50\\% off'] },

{ id: 'erlang', lang: 'tex', file: 'a.erl', detect: 'tex',
  src: `-module(a). % mod
f() -> {$%, "100% sure"}. % c
`, drop: ['% mod', '% c'], keep: ['$%', '"100% sure"'] },

{ id: 'matlab', lang: 'matlab', file: 'calc.m',
  src: `% comment
%{
block
%}
x = [1 2 3]'; % transpose then comment
s = 'it''s % not';
y = x' * 2;
`, drop: ['% comment', 'block', 'transpose then comment'], keep: ["[1 2 3]'", "'it''s % not'", "x' * 2"] },

{ id: 'vb', lang: 'vb', file: 'Module1.vb', detect: 'vb',
  src: `' comment
REM remark
Option Explicit
Dim s As String = "it's ' not"  ' trailing
Dim remark As Integer = 1
Sub Main()
End Sub
`, drop: ["' comment", 'REM remark', "' trailing"], keep: ['"it\'s \' not"', 'Dim remark As Integer'] },

{ id: 'pascal', lang: 'pascal', file: 'p.pas', detect: 'pascal',
  src: `program P;
{$APPTYPE CONSOLE}
{ comment }
(* block *)
begin
  writeln('it''s { not } // x'); // end
end.
`, drop: ['{ comment }', '(* block *)', '// end'], keep: ['{$APPTYPE CONSOLE}', "'it''s { not } // x'"] },

{ id: 'fortran', lang: 'fortran', file: 'p.f90', detect: 'fortran',
  src: `program p
  implicit none
  ! comment
  print *, 'it''s ! not'  ! trailing
end program p
`, drop: ['! comment', '! trailing'], keep: ["'it''s ! not'"] },

{ id: 'ada', lang: 'ada', file: 'hello.adb',
  src: `-- comment
with Ada.Text_IO;
procedure Hello is
begin
   Ada.Text_IO.Put_Line ("-- not"); -- end
end Hello;
`, drop: ['-- comment', '-- end'], keep: ['"-- not"'] },

{ id: 'nasm', lang: 'asm', file: 'a.asm', detect: 'asm', run: 'nasm',
  src: `section .data
msg db "hi ; not", 10 ; trailing
section .text
global _start
_start: ; label comment
    mov eax, 60
    xor edi, edi
    syscall
`, drop: ['; trailing', '; label comment'], keep: ['"hi ; not"'] },

{ id: 'elixir', lang: 'sh', file: 'a.ex',
  src: `# comment
defmodule A do
  @doc """
  # keep heredoc
  """
  def f, do: "#x" # c
end
`, drop: ['# comment', '# c'], keep: ['  # keep heredoc', '"#x"'] },

{ id: 'r', lang: 'sh', file: 'a.R',
  src: `# comment
x <- "#a" # c
print(x)
`, drop: ['# comment', '# c'], keep: ['"#a"'] },

{ id: 'graphql', lang: 'sh', file: 'schema.graphql',
  src: `# comment
type User {
  """desc # keep"""
  id: ID! # c
}
`, drop: ['# comment', '# c'], keep: ['"""desc # keep"""'] }
];

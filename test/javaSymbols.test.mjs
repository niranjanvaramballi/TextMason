import test from 'node:test';
import assert from 'node:assert/strict';
import { parseJava, JavaIndex, resolveType, resolveJavaSymbol, stripJava } from '../src/core/javaSymbols.mjs';

const ORDER = `package com.acme.order;

import com.acme.util.Util;
import com.acme.model.*;
import java.util.List;

/** Service. class Fake { } */
public class OrderService extends BaseService {
    private final OrderRepository repo;
    private List<Order> cache = null, other;
    static final String NAME = "class NotAType {";

    public OrderService(OrderRepository repo) { this.repo = repo; }

    public Order place(Customer c, int qty) {
        Order o = new Order(c);
        Util.log(OrderService.class.getName());
        repo.save(o);
        Status s = Status.NEW;
        return o;
    }

    private static class Helper implements Runnable {
        public void run() {}
    }

    enum Mode { FAST, SAFE("x") { }, SLOW; Mode() {} Mode(String s) {} }
}
`;
const FILES = {
  '/ws/src/main/java/com/acme/order/OrderService.java': ORDER,
  '/ws/src/main/java/com/acme/order/BaseService.java': 'package com.acme.order;\npublic abstract class BaseService {}\n',
  '/ws/src/main/java/com/acme/order/OrderRepository.java': 'package com.acme.order;\npublic interface OrderRepository {\n  void save(com.acme.model.Order o);\n}\n',
  '/ws/src/main/java/com/acme/model/Order.java': 'package com.acme.model;\npublic class Order {\n  public Order(Customer c) {}\n}\n',
  '/ws/src/main/java/com/acme/model/Customer.java': 'package com.acme.model;\npublic record Customer(String name) {}\n',
  '/ws/src/main/java/com/acme/model/Status.java': 'package com.acme.model;\npublic enum Status { NEW, DONE }\n',
  '/ws/src/main/java/com/acme/util/Util.java': 'package com.acme.util;\npublic final class Util {\n  public static void log(String s) {}\n}\n',
  '/ws/src/main/java/com/other/Util.java': 'package com.other;\npublic class Util {}\n',
};
const index = new JavaIndex();
for (const [f, s] of Object.entries(FILES)) index.update(f, s);
const FILE = '/ws/src/main/java/com/acme/order/OrderService.java';
const at = (needle, nth = 0) => { let i = -1; for (let k = 0; k <= nth; k++) i = ORDER.indexOf(needle, i + 1); return i; };

test('stripJava blanks comments and strings but keeps offsets', () => {
  const s = stripJava(ORDER);
  assert.equal(s.length, ORDER.length);
  assert.ok(!s.includes('class Fake'));
  assert.ok(!s.includes('NotAType'));
});

test('parseJava finds package, imports, nested types, members', () => {
  const info = parseJava(ORDER);
  assert.equal(info.package, 'com.acme.order');
  assert.deepEqual(info.imports.map((i) => i.name), ['com.acme.util.Util', 'com.acme.model', 'java.util.List']);
  assert.equal(info.imports[1].wildcard, true);
  assert.deepEqual(info.types.map((t) => t.qualified), ['OrderService', 'OrderService.Helper', 'OrderService.Mode']);
  const t = info.types[0]; assert.equal(t.line, 8);
  const names = info.members.map((m) => `${m.kind}:${m.name}`);
  for (const n of ['field:repo', 'field:cache', 'field:other', 'field:NAME', 'constructor:OrderService', 'method:place', 'method:run', 'enumConstant:FAST', 'enumConstant:SAFE', 'enumConstant:SLOW']) assert.ok(names.includes(n), n + ' in ' + names);
  assert.ok(!names.includes('method:log') && !names.includes('method:save') && !names.includes('field:o'));
});

test('resolveType: explicit import beats other packages', () => {
  const ctx = { file: FILE, info: parseJava(ORDER) };
  const r = resolveType('Util', ctx, index);
  assert.equal(r.length, 1); assert.equal(r[0].file, '/ws/src/main/java/com/acme/util/Util.java');
});
test('resolveType: same package, wildcard import, record, enum', () => {
  const ctx = { file: FILE, info: parseJava(ORDER) };
  assert.equal(resolveType('OrderRepository', ctx, index)[0].file, '/ws/src/main/java/com/acme/order/OrderRepository.java');
  assert.equal(resolveType('Customer', ctx, index)[0].file, '/ws/src/main/java/com/acme/model/Customer.java');
  assert.equal(resolveType('Status', ctx, index)[0].kind, 'enum');
  assert.equal(resolveType('com.other.Util', ctx, index)[0].file, '/ws/src/main/java/com/other/Util.java');
  assert.deepEqual(resolveType('List', ctx, index), []); // JDK type, not guessed
});
test('resolveJavaSymbol: Ctrl+Click on class in "new Order(c)"', () => {
  const r = resolveJavaSymbol({ file: FILE, src: ORDER, word: 'Order', qualifier: null, offset: at('Order(c)') }, index);
  assert.equal(r[0].file, '/ws/src/main/java/com/acme/model/Order.java'); assert.equal(r[0].line, 2);
});
test('resolveJavaSymbol: static member Util.log and enum constant Status.NEW', () => {
  const r = resolveJavaSymbol({ file: FILE, src: ORDER, word: 'log', qualifier: 'Util', offset: at('log(') }, index);
  assert.equal(r[0].file, '/ws/src/main/java/com/acme/util/Util.java'); assert.equal(r[0].line, 3);
  const e = resolveJavaSymbol({ file: FILE, src: ORDER, word: 'NEW', qualifier: 'Status', offset: at('NEW;') }, index);
  assert.equal(e[0].file, '/ws/src/main/java/com/acme/model/Status.java');
});
test('resolveJavaSymbol: method via field type (repo.save)', () => {
  const r = resolveJavaSymbol({ file: FILE, src: ORDER, word: 'save', qualifier: 'repo', offset: at('save(o)') }, index);
  assert.equal(r[0].file, '/ws/src/main/java/com/acme/order/OrderRepository.java'); assert.equal(r[0].line, 3);
});
test('resolveJavaSymbol: local variable and own field', () => {
  const r = resolveJavaSymbol({ file: FILE, src: ORDER, word: 'o', qualifier: null, offset: at('save(o)') + 5 }, index);
  assert.equal(r[0].kind, 'local'); assert.equal(r[0].line, 16);
  const f = resolveJavaSymbol({ file: FILE, src: ORDER, word: 'cache', qualifier: null, offset: ORDER.length - 5 }, index);
  assert.equal(f[0].kind, 'field');
});
test('resolveJavaSymbol: nested type in same file', () => {
  const r = resolveJavaSymbol({ file: FILE, src: ORDER + '\n// Helper', word: 'Helper', qualifier: null, offset: 0 }, index);
  assert.equal(r[0].qualified, 'OrderService.Helper');
});
test('index update/remove keeps simple-name map consistent', () => {
  const ix = new JavaIndex(); ix.update('/a/A.java', 'class A {}'); ix.update('/a/A.java', 'class B {}');
  assert.ok(!ix.bySimple.has('A')); assert.ok(ix.bySimple.has('B')); ix.remove('/a/A.java'); assert.equal(ix.size, 0);
});
test('performance: indexes 5000 files quickly', () => {
  const ix = new JavaIndex(); const t0 = Date.now();
  for (let i = 0; i < 5000; i++) ix.update(`/p/C${i}.java`, `package p${i % 50};\nimport x.Y;\npublic class C${i} {\n  private int a${i};\n  public void m${i}(int q) { if (q > 0) { m${i}(q - 1); } }\n}\n`);
  assert.ok(Date.now() - t0 < 5000, 'took ' + (Date.now() - t0));
});

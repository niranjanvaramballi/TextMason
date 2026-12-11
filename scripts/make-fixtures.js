// Creates the smoke-test fixture folder (Maven-style Java project, encodings, binary, 40 MB log).
const fs = require('fs'); const path = require('path');
const root = process.argv[2] || '/tmp/fx'; fs.rmSync(root, { recursive: true, force: true });
const w = (rel, data) => { const p = path.join(root, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, data); };
const J = 'src/main/java/com/acme/';
w(J + 'web/OrderController.java', 'package com.acme.web;\n\nimport com.acme.order.OrderService;\nimport com.acme.model.Order;\n\npublic class OrderController {\n    private final OrderService service = new OrderService(null);\n\n    public Order create(String name) {\n        return service.place(name);\n    }\n}\n');
w(J + 'order/OrderService.java', 'package com.acme.order;\n\nimport com.acme.model.Order;\nimport com.acme.util.Util;\n\npublic class OrderService {\n    private final OrderRepository repo;\n\n    public OrderService(OrderRepository repo) { this.repo = repo; }\n\n    public Order place(String name) {\n        Order o = new Order(name);\n        Util.log("placing");\n        repo.save(o);\n        return o;\n    }\n}\n');
w(J + 'order/OrderRepository.java', 'package com.acme.order;\n\nimport com.acme.model.Order;\n\npublic interface OrderRepository {\n    void save(Order order);\n}\n');
w(J + 'model/Order.java', 'package com.acme.model;\n\npublic class Order {\n    private final String name;\n    public Order(String name) { this.name = name; }\n}\n');
w(J + 'util/Util.java', 'package com.acme.util;\n\npublic final class Util {\n    public static void log(String s) { System.out.println(s); }\n}\n');
w('README.md', '# TextMason fixture\n\nSome **bold** text.\n\n- one\n- two\n');
w('utf16.txt', Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from('Hello UTF-16 ✓\r\nSecond line\r\n', 'utf16le')]));
w('latin.txt', Buffer.from([0x63, 0x61, 0x66, 0xe9, 0x20, 0x63, 0x72, 0xe8, 0x6d, 0x65, 0x0d, 0x0a]));
w('data.bin', Buffer.from(Array.from({ length: 4096 }, (_, i) => i % 256)));
w('sample.kini', 'section main\n  name = "x" ; comment\n  size = 0x1Fk\nend\n');
const fd = fs.openSync(path.join(root, 'big.log'), 'w'); let size = 0, line = 0; const chunk = [];
while (size < 40 * 1024 * 1024) { line++; const s = `2026-12-09T03:${String(line % 60).padStart(2, '0')}:00 INFO request id=${line} path=/api/orders status=200 ${line === 250000 ? 'ERROR needle' : ''}\n`; chunk.push(s); size += s.length; if (chunk.length >= 10000) { fs.writeSync(fd, chunk.join('')); chunk.length = 0; } }
fs.writeSync(fd, chunk.join('')); fs.closeSync(fd); console.log('fixtures in', root);

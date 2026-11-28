import { describe, expect, test, vi } from 'vitest'
import { firstRowsStatement } from './schemaAi'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)

describe('firstRowsStatement', () => {
  test('quotes the names of SQL, and doubles a quote in a name', () => {
    expect(
      firstRowsStatement({ schema: 'public', name: 'my "table"' }, 'sql'),
    ).toBe('select * from "public"."my ""table""" limit 100;')
  })

  test('uses Cypher for a node label and for a relationship type', () => {
    expect(
      firstRowsStatement({ schema: 'nodes', name: 'Person' }, 'cypher'),
    ).toBe('MATCH (n:`Person`) RETURN n LIMIT 100;')
    expect(
      firstRowsStatement(
        { schema: 'relationships', name: 'ACTED_IN' },
        'cypher',
      ),
    ).toBe('MATCH (a)-[r:`ACTED_IN`]->(b) RETURN a, r, b LIMIT 100;')
    expect(
      firstRowsStatement({ schema: 'nodes', name: 'My `Label`' }, 'cypher'),
    ).toBe('MATCH (n:`My ``Label```) RETURN n LIMIT 100;')
    expect(
      firstRowsStatement({ schema: 'nodes', name: "a\\u0060'b" }, 'cypher'),
    ).toBe("MATCH (n) WHERE 'a\\\\u0060\\'b' IN labels(n) RETURN n LIMIT 100;")
  })

  test('uses the syntax of MongoDB for a collection', () => {
    expect(
      firstRowsStatement({ schema: 'shop', name: 'orders' }, 'mongodb-shell'),
    ).toBe('db.getSiblingDB("shop").getCollection("orders").find().limit(100)')
  })
})

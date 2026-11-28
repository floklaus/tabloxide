import { describe, expect, test } from 'vitest'
import { planRequest } from './assistantSession'

describe('planRequest', () => {
  test('a MongoDB plan has the words and the tag of MongoDB', () => {
    const text = planRequest(
      'db.users.find()',
      '{}',
      true,
      false,
      'mongodb-shell',
    )

    expect(text).toContain('```mongodb\ndb.users.find()\n```')
    expect(text).toContain(
      'Plan from explain("executionStats") (measured times):',
    )
  })

  test('a Cypher plan names EXPLAIN and PROFILE', () => {
    const estimate = planRequest(
      'MATCH (n) RETURN n',
      '{}',
      false,
      false,
      'cypher',
    )
    const measured = planRequest(
      'MATCH (n) RETURN n',
      '{}',
      true,
      false,
      'cypher',
    )

    expect(estimate).toContain('```cypher\nMATCH (n) RETURN n\n```')
    expect(estimate).toContain('Plan from EXPLAIN (estimates only):')
    expect(measured).toContain('Plan from PROFILE (measured values):')
  })

  test('an SQL plan keeps EXPLAIN', () => {
    const text = planRequest('select 1', 'Seq Scan', false, false)

    expect(text).toContain('```sql\nselect 1\n```')
    expect(text).toContain('Plan from EXPLAIN (estimates only):')
  })
})

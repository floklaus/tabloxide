import { describe, expect, test } from 'vitest'
import { riskLabel } from './riskLabels'

describe('riskLabel', () => {
  test('names a block of PL/SQL or T-SQL that the application cannot check', () => {
    expect(riskLabel('unchecked', 'sql-tsql')).toContain('The block can change')
    expect(riskLabel('unchecked', 'sql-oracle')).toContain(
      'The block can change',
    )
    expect(riskLabel('drop', 'sql-mysql')).toBe('DROP removes an object')
  })

  test('uses the words of the query language', () => {
    expect(riskLabel('delete-without-where', 'sql')).toBe(
      'DELETE without WHERE removes all rows',
    )
    expect(riskLabel('delete-without-where', 'mongodb-shell')).toBe(
      'The statement deletes all documents of the collection',
    )
    expect(riskLabel('drop', 'mongodb-shell')).toContain('drops a collection')
    expect(riskLabel('delete-without-where', 'cypher')).toBe(
      'DELETE without a condition deletes each node or relationship that the pattern matches',
    )
    expect(riskLabel('update-without-where', 'cypher')).toContain(
      'each node or relationship that the pattern matches',
    )
    expect(riskLabel('drop', 'cypher')).toContain('index')
    expect(riskLabel('load-file', 'cypher')).toBe(
      'The statement reads a file or a URL from the database server',
    )
    expect(riskLabel('unchecked', 'cypher')).toContain('procedure')
    expect(riskLabel('unchecked', 'unknown')).toBe(
      'The application cannot check this statement',
    )
  })
})

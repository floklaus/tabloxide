import { describe, expect, test } from 'vitest'
import { OPEN_FILTERS, queryFileType, saveFilters } from './queryFiles'

describe('the files of the query languages', () => {
  test('a Cypher tab saves a .cypher file, and each other tab a .sql file', () => {
    expect(queryFileType('cypher').extension).toBe('cypher')
    expect(saveFilters('cypher')).toEqual([
      { name: 'Cypher', extensions: ['cypher'] },
    ])
    expect(saveFilters('sql')).toEqual([{ name: 'SQL', extensions: ['sql'] }])
    expect(queryFileType('mongodb-shell').extension).toBe('sql')
  })

  test('the open dialog shows the files of each language', () => {
    expect(OPEN_FILTERS).toEqual([
      { name: 'Query files', extensions: ['sql', 'cypher'] },
    ])
  })
})

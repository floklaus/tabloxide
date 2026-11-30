import { describe, expect, test } from 'vitest'
import { canEditRows } from './canEditRows'
import { makeProfile } from '../../test/fixtures'

describe('the engines that can change rows in the grid', () => {
  test('a PostgreSQL connection without the engine field can change rows', () => {
    const { engine: _engine, ...withoutEngine } = makeProfile({ id: 'pg' })
    const connections = [withoutEngine]

    expect(canEditRows(connections, 'pg')).toBe(true)
  })

  test('DuckDB can change rows, MongoDB cannot', () => {
    const connections = [
      makeProfile({ id: 'duck', engine: 'duckdb' }),
      makeProfile({ id: 'mongo', engine: 'mongodb' }),
    ]

    expect(canEditRows(connections, 'duck')).toBe(true)
    expect(canEditRows(connections, 'mongo')).toBe(false)
  })

  test('without a connection, rows cannot change', () => {
    expect(canEditRows([], 'gone')).toBe(false)
    expect(canEditRows([makeProfile({ id: 'pg' })], undefined)).toBe(false)
  })
})

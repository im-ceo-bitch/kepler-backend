import {DurableObject} from 'cloudflare:workers'
import {schema} from './schema.mjs'

// One private namespace and one stable name for the entire pilot. Devices,
// owner sessions, reservations and the daily ceiling share a transaction order.
// No HTTP endpoint: only the worker holding the DO binding can issue calls.
export class PilotStore extends DurableObject {
  constructor(ctx,env) {
    super(ctx,env)
    ctx.storage.transactionSync(() => {
      ctx.storage.sql.exec(schema).toArray()
      if (ctx.storage.sql.exec('PRAGMA foreign_keys').one().foreign_keys !== 1) throw Error('SQLite foreign keys required')
    })
  }

  executeBatch(commands) {
    const storage = this.ctx.storage
    return storage.transactionSync(() => commands.map(({query,values}) => {
      const cursor = storage.sql.exec(query,...values)
      // Drain RETURNING (including DELETE ... RETURNING) before the next
      // command. A failure anywhere aborts all writes in this RPC.
      const results = cursor.toArray()
      const {rowsRead,rowsWritten} = cursor
      const mutation = rowsWritten
        ? storage.sql.exec('SELECT changes() AS changes, last_insert_rowid() AS last_row_id').one()
        : {changes:0,last_row_id:0}
      return {success:true,results,meta:{rows_read:rowsRead,rows_written:rowsWritten,...mutation}}
    }))
  }
}

export function pilotDatabase(binding) {
  const prepared = new WeakMap()
  function prepare(query,values=[]) {
    const execute = async () => (await batch([statement]))[0]
    const statement = {
      bind(...values) { return prepare(query,values) },
      async first(column) {
        const row = (await execute()).results[0]
        if (!row) return null
        if (column === undefined) return row
        if (!Object.hasOwn(row,column)) throw Error('Missing result column')
        return row[column]
      },
      run:execute, all:execute
    }
    prepared.set(statement,{query,values})
    return statement
  }
  async function batch(statements) {
    const commands = statements.map(statement => {
      const command = prepared.get(statement)
      if (!command) throw Error('Foreign statement')
      return command
    })
    const store = binding.get(binding.idFromName('iumrah-ai-pilot-v1'))
    return store.executeBatch(commands)
  }
  return {prepare:query => prepare(query),batch}
}

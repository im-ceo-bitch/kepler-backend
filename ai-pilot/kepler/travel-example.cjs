// Local QA helper. Does not connect to a database, a provider or Wrangler.
// Verify the complete seed against an empty copy of the supplied Kepler schema.
'use strict'
const { DatabaseSync } = require('node:sqlite')
const { seedSQL,query } = require('../tests/travel-seed.cjs')
const { readFileSync,writeFileSync,mkdirSync } = require('node:fs')
const { join } = require('node:path')
const [folder,dest]=process.argv.slice(2)
if(!folder||!dest||process.argv.length!==4) throw Error('node kepler/travel-example.cjs <prebuilt-kepler-folder> <new-local-folder>')
const db=new DatabaseSync(':memory:')
const now=Date.now()
const sql='-- DEMO ONLY. Empty test HOTELS schema, before catalog-demo.sql. No production use.\n'+
    seedSQL(now).map(s=>s+';').join('\n')+'\n'
try{
  db.exec('PRAGMA foreign_keys=ON;'+readFileSync(join(folder,'empty-HOTELS.sql'),'utf8'))
  db.exec(sql)
  if(db.prepare('PRAGMA foreign_key_check').all().length)throw Error('Fixture constraint mismatch')
} finally{db.close()}
mkdirSync(dest,{mode:0o700})
writeFileSync(join(dest,'synthetic-only.sql'),sql,{flag:'wx'})
writeFileSync(join(dest,'query.json'),JSON.stringify(query(now),null,2)+'\n',{flag:'wx'})
console.log('Local synthetic rows checked in SQLite. Files written, no database modified.')

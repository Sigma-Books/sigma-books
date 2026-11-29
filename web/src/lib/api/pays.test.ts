import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { estPackPays, type PackPays } from './pays.ts';

// Pack d'exemple (pays factice ZZ) : les valeurs ne servent qu'aux tests.
const PACK: PackPays = {
	pays: [
		{
			code: 'ZZ',
			nom: 'Pays factice',
			devise: 'XXX',
			fuseau: 'UTC',
			langue: 'fr',
			identifiants: [{ code: 'TYPE_A', libelle: 'Type A' }]
		}
	],
	devises: [{ code: 'XXX', intitule: 'Devise factice', decimales: 2 }],
	fuseaux: [{ nom: 'UTC', decalage_minutes: 0 }],
	identifiants_bancaires: [{ code: 'TYPE_B', libelle: 'Type bancaire' }]
};

describe('pack pays', () => {
	it('un pack complet, types bancaires compris, est reconnu', () => {
		assert.equal(estPackPays(PACK), true);
		assert.equal(estPackPays({ ...PACK, identifiants_bancaires: [] }), true);
	});

	it('les types bancaires sont toujours rendus par l’API : leur absence est un refus', () => {
		const sans: Record<string, unknown> = { ...PACK };
		delete sans.identifiants_bancaires;
		assert.equal(estPackPays(sans), false);
		assert.equal(estPackPays({ ...PACK, identifiants_bancaires: 'IBAN' }), false);
		assert.equal(
			estPackPays({ ...PACK, identifiants_bancaires: [{ code: 'iban minuscule', libelle: 'x' }] }),
			false
		);
	});
});

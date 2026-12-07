import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { LigneReconnue } from './api/prelevements.ts';
import { fixerLangue } from './i18n/index.ts';
import {
	codesConnus,
	libelleNatureOperation,
	libelleRolePrelevement,
	libelleStatutControle,
	messageIgnoreePrelevement,
	messageMotifControle,
	operationDepuisChoix,
	reconnuesAProposer,
	sansRattachement
} from './prelevements.ts';

const ligne = (statut: string, reconnue: boolean, codes: string[] = []): LigneReconnue =>
	({
		statut,
		reconnue,
		controles: codes.map((code) => ({ code }))
	}) as unknown as LigneReconnue;

describe('opération à proposer', () => {
	it('le paiement et ses lignes rattachées, sans aucun calcul', () => {
		const r = operationDepuisChoix('P', [
			{ ligne: 'L1', sorte: 'prelevement', code: ' CODE_A ' },
			{ ligne: 'L2', sorte: 'frais' }
		]);
		assert.ok(r.ok);
		if (!r.ok) return;
		assert.deepEqual(r.operation, {
			paiement: 'P',
			prelevements: [{ code: 'CODE_A', ligne: 'L1' }],
			frais: ['L2']
		});
	});

	it('signale ce qui manque : paiement, code, ligne en double, paiement rattaché à lui-même', () => {
		const r = operationDepuisChoix('', [
			{ ligne: 'L1', sorte: 'prelevement', code: '' },
			{ ligne: 'L1', sorte: 'frais' }
		]);
		assert.ok(!r.ok);
		if (r.ok) return;
		assert.deepEqual([...r.problemes].sort(), [
			'code_absent',
			'ligne_en_double',
			'paiement_absent'
		]);
		const soi = operationDepuisChoix('P', [{ ligne: 'P', sorte: 'frais' }]);
		assert.ok(!soi.ok);
	});
});

describe('choix du paiement', () => {
	it('une ligne cochée « frais » puis choisie comme paiement perd son rattachement caché', () => {
		const r = sansRattachement({ L1: 'frais', L2: 'prelevement' }, { L2: 'CODE_A' }, 'L1');
		assert.deepEqual(r.sortes, { L2: 'prelevement' });
		assert.deepEqual(r.codes, { L2: 'CODE_A' });
		const sans = sansRattachement({ L1: 'prelevement' }, { L1: 'CODE_A' }, 'L1');
		assert.deepEqual(sans, { sortes: {}, codes: {} });
	});
});

describe('lignes reconnues', () => {
	it('ne propose que les lignes reconnues sans proposition en cours', () => {
		const lignes = [ligne('a_proposer', true), ligne('proposee', true), ligne('a_proposer', false)];
		assert.equal(reconnuesAProposer(lignes).length, 1);
	});

	it('les codes proposés viennent des contrôles du serveur, jamais du code', () => {
		assert.deepEqual(
			codesConnus([ligne('a_proposer', true, ['X', 'Y']), ligne('a_proposer', true, ['X'])]),
			['X', 'Y']
		);
	});
});

describe('messages', () => {
	it('statuts, rôles, natures et motifs du contrôle ont leur message', () => {
		fixerLangue('fr');
		assert.match(libelleStatutControle('ecart'), /Écart/);
		assert.match(libelleRolePrelevement('dette_collectee'), /collecte/);
		assert.equal(libelleNatureOperation('frais'), 'Frais');
		assert.match(messageMotifControle('seuil_depasse'), /seuil/);
		assert.match(messageMotifControle('zzz'), /non reconnu/);
		assert.match(messageIgnoreePrelevement('dates_differentes'), /une date/);
		assert.match(messageIgnoreePrelevement('autre'), /non reconnu/);
	});
});

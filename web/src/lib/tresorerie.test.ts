import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { AvertissementTresorerie } from './api/tresorerie.ts';
import { fixerLangue } from './i18n/index.ts';
import { regionalDe } from './regional-exemples.ts';
import {
	libelleTypeTresorerie,
	messageAlerteLigne,
	messageAvertissementReleve,
	messageAvertissementTresorerie,
	messageIgnoree,
	texteCourt
} from './tresorerie.ts';

const R = regionalDe();

describe('avertissements de trésorerie', () => {
	it('mettent en forme les montants du serveur avec la devise du dossier', () => {
		fixerLangue('fr');
		const a: AvertissementTresorerie = {
			code: 'caisse_plafond_depasse',
			solde: '600000',
			plafond: '500000'
		};
		const m = messageAvertissementTresorerie(a, R);
		assert.match(m, /plafond/);
		assert.ok(m.includes(R.devise));
		assert.ok(!m.includes('{'));
	});

	it('un détail manquant ou un code inconnu donne le message général', () => {
		fixerLangue('fr');
		const general = messageAvertissementTresorerie({ code: 'inconnu' }, R);
		assert.match(general, /ne sait pas expliquer/);
		assert.equal(messageAvertissementTresorerie({ code: 'caisse_solde_crediteur' }, R), general);
	});

	it('cite le motif du refus d’un brouillon d’écart', () => {
		fixerLangue('fr');
		const m = messageAvertissementTresorerie(
			{ code: 'brouillon_ecart_non_cree', raison: 'compte_inactif' },
			R
		);
		assert.match(m, /désactivé/);
		const inconnu = messageAvertissementTresorerie(
			{ code: 'brouillon_ecart_non_cree', raison: 'zzz' },
			R
		);
		assert.match(inconnu, /non reconnu/);
	});

	it('le compte d’écart non désigné se passe de détail', () => {
		fixerLangue('fr');
		assert.match(
			messageAvertissementTresorerie({ code: 'compte_ecart_non_designe' }, R),
			/compte d’écart/
		);
	});
});

describe('pays factice ZZ', () => {
	it('la devise et l’échelle viennent du dossier, jamais du code', () => {
		fixerLangue('fr');
		const zz = regionalDe({ pays: 'ZZ', devise: 'ZZD', decimales: 2, fuseau: 'UTC' });
		const m = messageAvertissementTresorerie(
			{ code: 'caisse_solde_crediteur', solde: '-12.5' },
			zz
		);
		assert.ok(m.includes('ZZD'));
		assert.ok(m.includes('-12,50'));
		assert.ok(!m.includes('XOF'));
	});
});

describe('lignes ignorées', () => {
	it('chaque code du serveur a son message, un inconnu le message général (jamais le code)', () => {
		fixerLangue('fr');
		for (const code of [
			'montant_nul',
			'devise_differente',
			'deja_proposee',
			'non_reconnue',
			'code_hors_regle',
			'dates_differentes',
			'compte_frais_non_designe',
			'montant_net_nul'
		]) {
			assert.ok(!messageIgnoree(code).includes('non reconnu par cette version'), code);
		}
		const inconnu = messageIgnoree('zzz_code');
		assert.match(inconnu, /non reconnu/);
		assert.ok(!inconnu.includes('zzz_code'));
	});
});

describe('relevés', () => {
	it('messages d’avertissement, d’alerte et de type', () => {
		fixerLangue('fr');
		assert.match(messageAvertissementReleve('lignes_deja_importees', 3), /3 ligne/);
		assert.match(messageAvertissementReleve('releve_soldes_ambigus'), /soldes lus/);
		assert.match(messageAvertissementReleve('autre'), /ne sait pas expliquer/);
		assert.match(messageAlerteLigne('libelle_formule'), /formule/);
		assert.match(libelleTypeTresorerie('portefeuille'), /Portefeuille/);
	});

	it('texteCourt coupe sans interpréter', () => {
		assert.equal(texteCourt('=SOMME(A1)', 200), '=SOMME(A1)');
		assert.equal(texteCourt('abcdef', 3), 'abc…');
		assert.equal(texteCourt('<img src=x onerror=alert(1)>', 200), '<img src=x onerror=alert(1)>');
	});
});

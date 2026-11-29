import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
	Condition,
	EcheancesEcriture,
	EcheancesTiers,
	LigneEcheance,
	LigneEcheanceTiers
} from './api/echeancier.ts';
import type { Uuid } from './api/types.ts';
import {
	ajouterPageEcheances,
	conditionVide,
	echeancesVides,
	corpsCondition,
	decrireCondition,
	decrireTerme,
	libelleSituation,
	libelleStatut,
	lirePourcentage,
	messageProbleme,
	revisionDeSaisie,
	remplacerLignes,
	ROLES_CONDITIONS,
	termeVide,
	type ConditionSaisie,
	type ProblemeCondition
} from './echeancier.ts';
import { fixerLangue } from './i18n/index.ts';
import { regionalDe } from './regional-exemples.ts';

const FR = regionalDe();
const EN = regionalDe({ langue: 'en', pays: 'SN' });

function saisie(surcharges: Partial<ConditionSaisie> = {}): ConditionSaisie {
	return { code: '30C-60J', libelle: '30 % comptant', termes: [termeVide()], ...surcharges };
}

describe('lecture d’une condition', () => {
	it('construit le corps : montants canoniques, nombres entiers, solde sans montant', () => {
		const r = corpsCondition(
			saisie({
				termes: [
					{ valeur: 'pourcentage', montant: '30,5', delai: 'jours', jours: '0', jour: '' },
					{ valeur: 'fixe', montant: '1 500', delai: 'fin_de_mois', jours: '10', jour: '' },
					{ valeur: 'solde', montant: '', delai: 'jour_du_mois_suivant', jours: '30', jour: '5' }
				]
			}),
			FR
		);
		assert.deepEqual(r, {
			ok: true,
			corps: {
				code: '30C-60J',
				libelle: '30 % comptant',
				termes: [
					{ valeur: 'pourcentage', montant: '30.5', delai: 'jours', jours: 0 },
					{ valeur: 'fixe', montant: '1500', delai: 'fin_de_mois', jours: 10 },
					{ valeur: 'solde', delai: 'jour_du_mois_suivant', jours: 30, jour: 5 }
				]
			}
		});
	});

	it('un pourcentage garde ses décimales même quand la devise n’en a pas', () => {
		assert.equal(lirePourcentage('12,5', FR), '12.5');
		assert.equal(lirePourcentage('12.5', EN), '12.5');
		assert.equal(lirePourcentage('douze', FR), null);
	});

	it('signale les problèmes de forme, terme par terme', () => {
		const r = corpsCondition(
			saisie({
				code: '',
				libelle: 'x'.repeat(101),
				termes: [
					{ valeur: 'fixe', montant: 'abc', delai: 'jours', jours: '3', jour: '' },
					{ valeur: 'solde', montant: '', delai: 'jours', jours: '1,5', jour: '' },
					{ valeur: 'solde', montant: '', delai: 'jour_du_mois_suivant', jours: '0', jour: '40' }
				]
			}),
			FR
		);
		assert.equal(r.ok, false);
		if (r.ok) return;
		const codes = r.problemes.map((p: ProblemeCondition) =>
			p.champ === 'terme' ? `terme${p.rang}:${p.code}` : `${p.champ}:${p.code}`
		);
		assert.deepEqual(codes, [
			'code:vide',
			'libelle:trop_long',
			'terme0:montant',
			'terme1:jours',
			'terme2:jour'
		]);
		for (const p of r.problemes) {
			const message = messageProbleme(p);
			assert.ok(message !== '' && !message.includes('{') && !message.startsWith('erreur.'));
		}
	});

	it('une condition sans terme est refusée avant l’envoi', () => {
		const r = corpsCondition(saisie({ termes: [] }), FR);
		assert.equal(r.ok, false);
	});

	it('le formulaire vide part d’un seul terme, le solde', () => {
		assert.deepEqual(conditionVide().termes, [termeVide('solde')]);
		assert.ok(ROLES_CONDITIONS.includes('administrateur'));
		assert.ok(!ROLES_CONDITIONS.includes('auditeur'));
	});
});

describe('affichage des termes', () => {
	const condition: Condition = {
		id: '66666666-6666-4666-8666-666666666666' as Uuid,
		code: 'X',
		libelle: 'x',
		actif: true,
		termes: [
			{ valeur: 'pourcentage', montant: '30.5', delai: 'jours', jours: 0 },
			{ valeur: 'fixe', montant: '1500', delai: 'fin_du_mois_suivant', jours: 1 },
			{ valeur: 'solde', delai: 'jour_du_mois_suivant', jours: 30, jour: 0 },
			{ valeur: 'solde', delai: 'jour_du_mois_suivant', jours: 30, jour: 5 }
		]
	};

	it('décrit chaque terme dans la langue et le format du dossier', () => {
		fixerLangue('fr');
		const d = decrireCondition(condition, FR);
		assert.equal(d[0], '30,5 %, à 0 jour');
		assert.match(d[1] ?? '', /1\s?500\sXOF fixes, à 1 jour après la fin du mois suivant/);
		assert.equal(d[2], 'le solde, à 30 jours, puis à la fin du mois suivant');
		assert.equal(d[3], 'le solde, à 30 jours, puis le 5 du mois suivant');
		assert.equal(decrireTerme(condition.termes[0]!, FR), d[0]);
	});

	it('statut et situation ont un libellé ; un code inconnu est rendu tel quel', () => {
		fixerLangue('fr');
		assert.equal(libelleStatut('partiellement_reglee'), 'Partiellement réglée');
		assert.equal(libelleSituation('echue'), 'Échue');
		assert.equal(libelleSituation('a_echoir'), 'À échoir');
		assert.equal(libelleStatut('inconnu_du_futur'), 'inconnu_du_futur');
	});
});

describe('révision', () => {
	it('exige une date réelle et un motif sûr', () => {
		assert.deepEqual(revisionDeSaisie(2, '2026-05-15', ' Accord '), {
			ok: true,
			corps: { position: 2, nouvelle_echeance: '2026-05-15', motif: 'Accord' }
		});
		assert.deepEqual(revisionDeSaisie(2, '2026-02-30', 'ok'), { ok: false, problemes: ['date'] });
		assert.deepEqual(revisionDeSaisie(2, '2026-05-15', '   '), { ok: false, problemes: ['motif'] });
		assert.deepEqual(revisionDeSaisie(2, '', 'a\u0007b'), {
			ok: false,
			problemes: ['date', 'motif']
		});
		assert.equal(revisionDeSaisie(2, '2026-05-15', 'é'.repeat(201)).ok, false);
		assert.equal(revisionDeSaisie(2, '2026-05-15', 'é'.repeat(200)).ok, true);
	});
});

describe('mise à jour après une révision réussie', () => {
	const ligne = (position: number, echeance: string): LigneEcheance => ({
		position,
		compte: '411000',
		tiers: '22222222-2222-4222-8222-222222222222' as Uuid,
		sens: 'debit',
		montant: '100',
		echeance_initiale: null,
		echeance,
		residuel: '100',
		statut: 'ouverte',
		situation: 'a_echoir',
		retard_jours: null,
		revisions: []
	});
	const ecriture = (id: string, lignes: LigneEcheance[]): EcheancesEcriture => ({
		id: id as Uuid,
		date_comptable: '2026-03-01',
		au: '2026-03-02',
		lignes
	});

	it('remplace la ligne rendue par le serveur sans relecture, et garde le reste', () => {
		const a = ecriture('33333333-3333-4333-8333-333333333333', [
			ligne(1, '2026-04-01'),
			ligne(2, '2026-05-01')
		]);
		const b = ecriture('44444444-4444-4444-8444-444444444444', [ligne(1, '2026-06-01')]);
		const rendue = ecriture(a.id, [ligne(2, '2026-07-01')]);
		const suite = remplacerLignes([a, b], rendue);
		assert.deepEqual(
			suite[0]?.lignes.map((l) => l.echeance),
			['2026-04-01', '2026-07-01']
		);
		assert.equal(suite[1], b);
		// Les entrées reçues ne sont pas modifiées.
		assert.equal(a.lignes[1]?.echeance, '2026-05-01');
	});
});

describe('échéancier d’un tiers : pages regroupées par écriture', () => {
	const U = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}` as Uuid;
	const ligne = (ecriture: number, position: number, residuel = '100'): LigneEcheanceTiers => ({
		ecriture: U(ecriture),
		numero: `VT-2026-${String(ecriture).padStart(6, '0')}`,
		date_comptable: '2026-03-01',
		libelle: `Libellé ${ecriture}`,
		position,
		compte: '4111',
		tiers: U(900),
		sens: 'debit',
		montant: '100',
		echeance_initiale: null,
		echeance: '2026-04-01',
		residuel,
		statut: 'ouverte',
		situation: 'a_echoir',
		retard_jours: null,
		revisions: []
	});
	const page = (lignes: LigneEcheanceTiers[], suivant: string | null = null): EcheancesTiers => ({
		id: U(900),
		au: '2026-03-15',
		lignes,
		suivant
	});

	it('regroupe les lignes par écriture avec numéro et libellé, sans champ en trop', () => {
		const r = ajouterPageEcheances(
			echeancesVides(),
			page([ligne(1, 1), ligne(1, 2), ligne(2, 1)], '3-1')
		);
		assert.deepEqual(
			r.ecritures.map((e) => [e.id, e.lignes.map((l) => l.position)]),
			[
				[U(1), [1, 2]],
				[U(2), [1]]
			]
		);
		assert.equal(r.ecritures[0]?.au, '2026-03-15');
		assert.equal(r.ecritures[0]?.date_comptable, '2026-03-01');
		assert.equal(r.numeros.get(U(2)), 'VT-2026-000002');
		assert.equal(r.libelles.get(U(1)), 'Libellé 1');
		// Les champs propres à l'écriture ne restent pas sur la ligne.
		assert.equal('numero' in (r.ecritures[0]!.lignes[0] as object), false);
		assert.equal('libelle' in (r.ecritures[0]!.lignes[0] as object), false);
	});

	it('une écriture qui court sur deux pages garde ses lignes ; une ligne relue est remplacée', () => {
		const p1 = ajouterPageEcheances(echeancesVides(), page([ligne(1, 1)], '1-1'));
		const p2 = ajouterPageEcheances(p1, page([ligne(1, 1, '40'), ligne(1, 2), ligne(2, 1)]));
		assert.equal(p2.ecritures.length, 2);
		assert.deepEqual(
			p2.ecritures[0]?.lignes.map((l) => [l.position, l.residuel]),
			[
				[1, '40'],
				[2, '100']
			]
		);
		// L'entrée n'est pas modifiée.
		assert.equal(p1.ecritures[0]?.lignes.length, 1);
		assert.equal(p1.ecritures[0]?.lignes[0]?.residuel, '100');
	});
});

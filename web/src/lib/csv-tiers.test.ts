import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
	BalanceAgee,
	BalanceAuxiliaire,
	GrandLivreAuxiliaire,
	Releve
} from './api/editions-tiers.ts';
import { optionsCsvParDefaut } from './csv.ts';
import {
	csvBalanceAgee,
	csvBalanceTiers,
	csvEditionTiers,
	csvGrandLivreTiers,
	csvReleve,
	nomFichierEditionTiers,
	type ContexteCsvTiers
} from './csv-tiers.ts';
import { annuaireDe } from './editions-tiers.ts';
import { regionalDe } from './regional-exemples.ts';

const T1 = '7a1d0000-0000-4000-8000-000000000001';
// Pays factice ZZ : aucune valeur de pays n'est supposée par l'export.
const ZZ = regionalDe({ pays: 'ZZ', devise: 'ZZD', decimales: 2, langue: 'fr', fuseau: 'UTC' });
const contexte: ContexteCsvTiers = {
	nomDossier: 'Société Test',
	regional: ZZ,
	exercices: [{ code: '2026', debut: '2026-01-01', fin: '2026-12-31' }],
	options: optionsCsvParDefaut(ZZ),
	annuaire: annuaireDe([{ id: T1, nom: '=Client', code: 'C001' }], [])
};
const entete = {
	exercice: null,
	du: '2026-01-01',
	au: '2026-03-31',
	mode: 'provisoire' as const,
	brouillons_exclus: { desequilibres: 1, illisibles: 0 },
	lignes_collectives_sans_tiers: 2,
	avertissements: []
};
const col = (debit: string, credit: string) => ({ debit, credit });
const lignes = (csv: string): string[] =>
	csv
		.replace('﻿', '')
		.split('\r\n')
		.filter((l) => l !== '');

describe('export CSV des éditions de tiers', () => {
	it('balance âgée : en-tête, tranches débit et crédit, totaux, texte neutralisé', () => {
		const b = {
			...entete,
			bornes: [30],
			colonnes: [
				{ nature: 'non_echu', de: null, a: null },
				{ nature: 'retard', de: 1, a: 30 },
				{ nature: 'retard', de: 31, a: null }
			],
			totaux: {
				colonnes: [col('10.50', '0'), col('0', '2'), col('1', '0')],
				soldes_debiteurs: '11.50',
				soldes_crediteurs: '2'
			},
			comptes: [
				{ compte: '411', totaux: { colonnes: [], soldes_debiteurs: '0', soldes_crediteurs: '0' } }
			],
			tiers: [
				{
					compte: '411',
					tiers: T1,
					colonnes: [col('10.50', '0'), col('0', '2'), col('1', '0')],
					solde: '9.50',
					lignes: []
				}
			],
			suivant: null
		} as unknown as BalanceAgee;
		const l = lignes(csvBalanceAgee(b, contexte));
		assert.ok(l.includes('Dossier;Société Test'));
		assert.ok(l.includes('Devise;ZZD'));
		assert.ok(l.includes('Mode;provisoire'));
		assert.ok(l.includes('Date de l’édition;2026-03-31'));
		assert.ok(l.includes('Brouillons exclus;1'));
		assert.ok(l.includes('Lignes sans tiers écartées;2'));
		assert.ok(
			l.some((x) =>
				x.startsWith(
					'Compte;Code du tiers;Tiers;Non échu (Débit);Non échu (Crédit);1 à 30 jours (Débit)'
				)
			)
		);
		assert.ok(l.includes("411;C001;'=Client;10,50;0,00;0,00;2,00;1,00;0,00;9,50"));
		assert.ok(l.includes(';Totaux;;10,50;0,00;0,00;2,00;1,00;0,00;'));
		assert.ok(l.includes(';Soldes débiteurs;;11,50'));
	});

	it('grand livre et relevé : ouverture, lignes avec échéance, résiduel, statut, lettres, solde final', () => {
		const bloc = {
			compte: '411',
			tiers: T1,
			solde_ouverture: '-0',
			lignes: [
				{
					ecriture: null,
					numero: null,
					position: 1,
					provisoire: true,
					date: '2026-03-01',
					journal: 'VT',
					date_valeur_comptable: null,
					libelle: 'Facture, "n°1"',
					debit: '100',
					credit: '0',
					solde: '100',
					echeance: '2026-03-31',
					residuel: '40',
					statut: 'partiellement_reglee',
					lettres: [
						{ lettre: 'A', posterieure: false },
						{ lettre: 'B', posterieure: true }
					]
				}
			],
			total_debit: '100',
			total_credit: '0',
			solde_final: '100'
		};
		const gl = {
			...entete,
			exercice: '2026',
			blocs: [bloc],
			suivant: null
		} as unknown as GrandLivreAuxiliaire;
		const l = lignes(csvGrandLivreTiers(gl, contexte));
		assert.ok(l.includes('Exercice;2026;2026-01-01;2026-12-31'));
		assert.ok(l.includes('Période;2026-01-01;2026-03-31'));
		assert.ok(l.includes("411;C001;'=Client;;;;;Solde d’ouverture;;;;;0,00"));
		assert.ok(
			l.includes(
				'411;C001;\'=Client;2026-03-01;VT;;;"Facture, ""n°1""";2026-03-31;100,00;0,00;100,00;40,00;Partiellement réglée;A B'
			)
		);
		assert.ok(l.includes("411;C001;'=Client;;;;;Totaux et solde final;;100,00;0,00;100,00"));
		const r = {
			...entete,
			id: T1,
			contenu: 'ouvertes',
			blocs: [bloc],
			suivant: null
		} as unknown as Releve;
		const lr = lignes(csvReleve(r, contexte));
		assert.ok(lr.includes('Date de l’édition;2026-03-31'));
		assert.ok(lr.includes('Contenu;Lignes ouvertes à une date'));
	});

	it('balance auxiliaire et aiguillage', () => {
		const b = {
			...entete,
			format: 2,
			colonnes: ['solde_debiteur', 'solde_crediteur'],
			lignes: [{ compte: '411', tiers: T1, valeurs: ['5', '0'] }],
			totaux: ['5', '0'],
			totaux_comptes: [{ compte: '411', totaux: ['5', '0'] }],
			suivant: null
		} as unknown as BalanceAuxiliaire;
		const l = lignes(csvBalanceTiers(b, contexte));
		assert.ok(l.includes('Compte;Code du tiers;Tiers;Solde débiteur;Solde créditeur'));
		assert.ok(l.includes("411;C001;'=Client;5,00;0,00"));
		assert.ok(l.includes(';Totaux;;5,00;0,00'));
		assert.equal(
			csvEditionTiers({ nature: 'balance', edition: b }, contexte),
			csvBalanceTiers(b, contexte)
		);
	});

	it('nom de fichier sûr', () => {
		assert.equal(
			nomFichierEditionTiers('balance-agee', '2026-03-31', 'definitif'),
			'tiers-balance-agee-2026-03-31-definitif.csv'
		);
		assert.equal(nomFichierEditionTiers('../x', '2026/03', 'a b'), 'tiers-x-202603-ab.csv');
	});
});

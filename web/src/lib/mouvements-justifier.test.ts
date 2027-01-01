import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { client, json } from './api/client-de-test.ts';
import {
	estTableau,
	ETATS_MOUVEMENT,
	lireTableau,
	PAGE_MOUVEMENTS,
	parametres,
	SANS_FILTRE
} from './api/mouvements-justifier.ts';
import { lireUuid, type Uuid } from './api/types.ts';
import { chercher } from './i18n/index.ts';
import {
	filtresDepuisAdresse,
	libelleAlerteMouvement,
	libelleEtatMouvement,
	lignesParDevise,
	montantDeLigne
} from './mouvements-justifier.ts';

const u = (n: number): Uuid => {
	const v = lireUuid(`00000000-0000-4000-8000-${String(n).padStart(12, '0')}`);
	if (v === null) throw new Error('uuid');
	return v;
};
const regional = { langue: 'fr', devise: 'XOF', decimales: 0, fuseau: 'UTC', pays: 'ZZ' } as never;

const ligne = (surcharge: object = {}) => ({
	id: u(10),
	date: '2026-03-15',
	montant: '-1500.50',
	montant_releve: '-2000',
	devise: 'EUR',
	libelle: '=HYPERLINK("x")',
	alertes: [{ champ: 'libelle', code: 'libelle_formule' }],
	compte_tresorerie: { id: u(11), nom: 'Banque', compte: '521', journal: 'BQ' },
	periode: u(12),
	etat: 'aucune',
	demande: null,
	...surcharge
});
const tableau = (surcharge: object = {}) => ({
	synthese: [
		{
			periode: { id: u(12), debut: '2026-01-01', fin: '2026-03-31', exercice: '2026' },
			devise: 'EUR',
			etat: 'aucune',
			lignes: 2,
			entrees: '10.5',
			sorties: '-3',
			demandes: 0,
			reponses: 0,
			pieces: 0
		}
	],
	synthese_complete: true,
	lignes: [ligne()],
	total: 1,
	suivant: null,
	...surcharge
});

test('les états du tableau sont ceux de la source Rust', () => {
	const src = readFileSync(
		new URL('../../../crates/api/src/base/mouvements_justifier.rs', import.meta.url),
		'utf8'
	);
	const m = /pub const ETATS: \[&str; \d+\] = \[([^\]]*)\]/.exec(src);
	assert.ok(m);
	const rust = [...m[1].matchAll(/"([a-z]+)"/g)].map((x) => x[1]);
	assert.deepEqual([...ETATS_MOUVEMENT], rust);
});

test('chaque état et chaque alerte connue a un libellé de l’interface', () => {
	for (const e of ETATS_MOUVEMENT) assert.ok(chercher(`mj.etat.${e}`), e);
	assert.equal(libelleEtatMouvement('inconnu').includes('inconnu'), true);
	for (const a of ['libelle_formule', 'caractere_bidirectionnel']) {
		assert.ok(chercher(`releve.alerte.${a}`), a);
		assert.notEqual(libelleAlerteMouvement(a), libelleAlerteMouvement('zzz'));
	}
});

test('la garde accepte la réponse du serveur et refuse une forme altérée', () => {
	assert.equal(estTableau(tableau()), true);
	assert.equal(estTableau(tableau({ suivant: '2026-03-15_' + u(10) })), true);
	for (const mauvais of [
		tableau({ total: '1' }),
		tableau({ lignes: [ligne({ montant: 1500 })] }),
		tableau({ lignes: [ligne({ montant: '1e3' })] }),
		tableau({ lignes: [ligne({ etat: 'autre' })] }),
		tableau({ lignes: [ligne({ devise: 'eur' })] }),
		tableau({ lignes: [ligne({ alertes: [{ champ: 'x', code: '<b>' }] })] }),
		tableau({ synthese_complete: 'oui' }),
		tableau({ suivant: '../x' }),
		null
	]) {
		assert.equal(estTableau(mauvais), false);
	}
});

test('les filtres illisibles de l’adresse sont ignorés, jamais transmis', () => {
	const f = filtresDepuisAdresse(
		new URLSearchParams('exercice=../x&periode=' + u(3) + '&etat=piege&devise=%20eur%20')
	);
	assert.deepEqual(f, { exercice: null, periode: u(3), etat: null, devise: 'EUR' });
	assert.equal(filtresDepuisAdresse(new URLSearchParams('devise=EURO')).devise, null);
	assert.deepEqual(filtresDepuisAdresse(new URLSearchParams('')), SANS_FILTRE);
});

test('la requête ne porte que les filtres posés', () => {
	assert.equal(parametres(SANS_FILTRE, null).toString(), `limite=${PAGE_MOUVEMENTS}`);
	const p = parametres(
		{ exercice: u(1), periode: u(2), etat: 'ouverte', devise: 'XOF' },
		'2026-03-15_' + u(9)
	);
	assert.equal(p.get('etat'), 'ouverte');
	assert.equal(p.get('devise'), 'XOF');
	assert.equal(p.get('apres'), '2026-03-15_' + u(9));
	assert.equal(parametres(SANS_FILTRE, '../x').has('apres'), false);
});

test('lireTableau appelle la route du dossier en lecture', async () => {
	const { api, appels } = client(() => json(tableau()));
	const t = await lireTableau(api, u(1), u(2), { ...SANS_FILTRE, etat: 'repondue' });
	assert.equal(t.total, 1);
	const a = appels.find((x) => x.chemin.includes('mouvements-a-justifier'));
	assert.ok(a);
	assert.equal(a.methode, 'GET');
	assert.ok(a.chemin.startsWith(`/api/cabinets/${u(1)}/dossiers/${u(2)}/mouvements-a-justifier?`));
	assert.ok(a.chemin.includes('etat=repondue'));
});

test('un montant est affiché dans sa devise, jamais dans celle du dossier', () => {
	assert.ok(montantDeLigne('-1500.5', 'EUR', regional).endsWith('\u00a0EUR'));
	assert.equal(montantDeLigne('-1500.5', null, regional).includes('XOF'), false);
});

test('les lignes se comptent par devise, sans somme entre devises', () => {
	const g = (devise: string | null, lignes: number) => ({ devise, lignes }) as never;
	assert.deepEqual(lignesParDevise([g('EUR', 2), g('XOF', 1), g('EUR', 3)]), [
		{ devise: 'EUR', lignes: 5 },
		{ devise: 'XOF', lignes: 1 }
	]);
});

test('l’écran n’injecte jamais de HTML ni ne charge d’adresse externe', async () => {
	const { readFile } = await import('node:fs/promises');
	for (const chemin of [
		'src/lib/composants/justification/TableauMouvements.svelte',
		'src/routes/(app)/justification/+page.svelte'
	]) {
		const texte = await readFile(new URL(`../../${chemin}`, import.meta.url), 'utf8');
		assert.equal(
			/\{@html|innerHTML|outerHTML|insertAdjacentHTML|srcdoc/.test(texte),
			false,
			chemin
		);
		assert.equal(/https?:\/\/|blob:|data:/.test(texte), false, chemin);
	}
});

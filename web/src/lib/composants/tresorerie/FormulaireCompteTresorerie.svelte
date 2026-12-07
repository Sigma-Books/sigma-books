<!--
	Création assistée d'un compte de trésorerie : le serveur crée le sous-compte (du compte par défaut
	du type, une donnée du plan) et le journal (premier code libre), sauf si l'on en indique soi-même,
	ou reprend un journal de trésorerie existant. Devise : celle de tenue du dossier, jamais choisie ici.
	Le serveur décide et refuse (devise, type incohérent, journal déjà pris, numérotation épuisée).
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		creerCompteTresorerie,
		TYPES_TRESORERIE,
		type CompteTresorerie,
		type CorpsCreationCompte,
		type TypeTresorerie
	} from '#lib/api/tresorerie.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { diagnostiquerMontant } from '#lib/montants.ts';
	import type { Regional } from '#lib/regional.ts';
	import { libelleTypeTresorerie } from '#lib/tresorerie.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		oncree: (compte: CompteTresorerie) => void;
	}

	let { cabinet, dossier, regional, oncree }: Props = $props();

	let type = $state<TypeTresorerie>('banque');
	let nom = $state('');
	let plafond = $state('');
	let segment = $state('');
	let codeJournal = $state('');
	let journalExistant = $state('');
	let tente = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let cree = $state<CompteTresorerie | null>(null);
	let zone = $state<HTMLElement>();

	const NOM_MAX = 100;
	const probleme = $derived.by(() => {
		if (nom.trim() === '') return 'Le nom est obligatoire.';
		if ([...nom.trim()].length > NOM_MAX)
			return `Le nom est trop long (${NOM_MAX} caractères au plus).`;
		if (type === 'caisse' && plafond.trim() !== '') {
			const l = diagnostiquerMontant(plafond, regional);
			if (!l.ok)
				return 'Le plafond n’est pas un montant lisible (nombre de décimales de la devise).';
			if (/^0(\.0*)?$/.test(l.montant)) return 'Le plafond doit être strictement positif.';
		}
		if (journalExistant.trim() !== '' && (segment.trim() !== '' || codeJournal.trim() !== '')) {
			return 'Reprendre un journal existant exclut le segment et le code de journal.';
		}
		return null;
	});

	async function creer(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		tente = true;
		erreur = null;
		cree = null;
		if (enCours || probleme !== null) return;
		const corps: CorpsCreationCompte = { type, nom: nom.trim() };
		if (type === 'caisse' && plafond.trim() !== '') {
			const l = diagnostiquerMontant(plafond, regional);
			if (l.ok) corps.plafond = l.montant;
		}
		if (segment.trim() !== '') corps.segment = segment.trim();
		if (codeJournal.trim() !== '') corps.code_journal = codeJournal.trim();
		if (journalExistant.trim() !== '') corps.journal_existant = journalExistant.trim();
		enCours = true;
		try {
			cree = await creerCompteTresorerie(api, cabinet, dossier, corps);
			nom = '';
			plafond = '';
			segment = '';
			codeJournal = '';
			journalExistant = '';
			tente = false;
			oncree(cree);
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}
</script>

<section aria-labelledby="titre-creation-treso">
	<h2 id="titre-creation-treso">Créer un compte de trésorerie</h2>
	<p class="aide">
		La création est assistée : le serveur ajoute un sous-compte du compte par défaut du type et un
		journal (premier code libre). La devise est celle de tenue du dossier ({regional.devise}).
	</p>
	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}
			<MessageMetier {erreur} contexte="Le compte n’a pas été créé." />
		{/if}
		{#if cree}
			<div class="message message-succes" role="status">
				<p>
					Compte créé : <bdi>{cree.nom}</bdi>, compte
					<span class="mono">{cree.compte.numero}</span>, journal
					<span class="mono">{cree.journal.code}</span>.
				</p>
			</div>
		{/if}
	</div>
	<form onsubmit={creer} novalidate>
		<div class="grille-filtre">
			<div class="champ">
				<label for="treso-type">Type</label>
				<select id="treso-type" bind:value={type}>
					{#each TYPES_TRESORERIE as t (t)}
						<option value={t}>{libelleTypeTresorerie(t)}</option>
					{/each}
				</select>
			</div>
			<div class="champ">
				<label for="treso-nom">Nom</label>
				<input
					id="treso-nom"
					type="text"
					bind:value={nom}
					maxlength={NOM_MAX}
					autocomplete="off"
					aria-invalid={tente && nom.trim() === '' ? 'true' : undefined}
					aria-describedby="treso-probleme"
				/>
			</div>
			{#if type === 'caisse'}
				<div class="champ">
					<label for="treso-plafond">Plafond de caisse ({regional.devise}, facultatif)</label>
					<input
						id="treso-plafond"
						type="text"
						inputmode="decimal"
						bind:value={plafond}
						autocomplete="off"
					/>
					<span class="aide">
						Aucun plafond par défaut : seul le dossier en fixe un. Un dépassement est signalé,
						jamais bloqué.
					</span>
				</div>
			{/if}
		</div>
		<details>
			<summary>Numérotation et reprise d’un journal (facultatif)</summary>
			<div class="grille-filtre">
				<div class="champ">
					<label for="treso-segment">Segment du sous-compte (par exemple 05)</label>
					<input
						id="treso-segment"
						type="text"
						bind:value={segment}
						maxlength="10"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="treso-code">Code du journal à créer</label>
					<input
						id="treso-code"
						type="text"
						bind:value={codeJournal}
						maxlength="10"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="treso-existant">Reprendre un journal de trésorerie existant (code)</label>
					<input
						id="treso-existant"
						type="text"
						bind:value={journalExistant}
						maxlength="10"
						autocomplete="off"
					/>
					<span class="aide">
						Le compte et le type sont ceux du journal repris ; segment et code ne s’appliquent alors
						pas.
					</span>
				</div>
			</div>
		</details>
		<p id="treso-probleme" class="aide" role={tente && probleme !== null ? 'alert' : undefined}>
			{tente && probleme !== null ? probleme : ''}
		</p>
		<button type="submit" class="bouton" disabled={enCours}>Créer le compte</button>
	</form>
</section>

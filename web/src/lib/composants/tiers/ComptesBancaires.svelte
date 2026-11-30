<!--
	Coordonnées bancaires d'un tiers (RIB, IBAN, portefeuille, autre : types de l'API). Le serveur
	les refuse à l'auditeur (403) : l'interface affiche ce qu'il renvoie et rien de plus. Choix de
	champs d'après Odoo (`res_bank_views.xml:86-95` : numéro, établissement, devise) et Tryton
	(`bank_account_number_list_sequence.xml:5-7` : type, numéro). Toute modification est journalisée
	et alerte les administrateurs (ADR 0031 point 3). La liste part entière à chaque enregistrement.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import type { TypeIdentifiant } from '#lib/api/pays.ts';
	import type { Resultat } from '#lib/api/resultat.ts';
	import { modifierComptesBancaires, type ComptesBancairesTiers } from '#lib/api/tiers.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import { tick } from 'svelte';
	import AvertissementsTiers from './AvertissementsTiers.svelte';
	import {
		BORNES,
		compteVide,
		comptesChanges,
		corpsComptes,
		diagnostiquerComptes,
		libelleTypeIdentifiant,
		lignesComptes,
		messageProbleme,
		messageTiers,
		typesProposes,
		type LigneCompte
	} from '#lib/tiers.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		tiers: Uuid;
		/** `null` : non demandé (rôle sans accès aux coordonnées bancaires). */
		initial: Resultat<ComptesBancairesTiers> | null;
		typesBancaires: readonly TypeIdentifiant[] | null;
		peutModifier: boolean;
	}

	let { cabinet, dossier, tiers, initial, typesBancaires, peutModifier }: Props = $props();

	const depart = (): ComptesBancairesTiers | null => (initial?.ok ? initial.valeur : null);
	let lues = $state.raw<ComptesBancairesTiers | null>(depart());
	let lignes = $state<LigneCompte[]>(lignesComptes(depart()?.comptes ?? []));
	let avant = $state.raw<LigneCompte[]>(lignesComptes(depart()?.comptes ?? []));
	let tente = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let succes = $state(false);
	let rien = $state(false);
	let zone = $state<HTMLElement>();
	let formDom = $state<HTMLFormElement>();

	const problemes = $derived(tente ? diagnostiquerComptes(lignes) : []);
	const messagesDe = (champ: string): string[] =>
		problemes.filter((p) => p.champ === champ).map(messageProbleme);
	const idErreur = (champ: string): string => `cb-err-${champ.replace(/:/g, '-')}`;
	const decrit = (champ: string): string | undefined =>
		messagesDe(champ).length > 0 ? idErreur(champ) : undefined;

	async function montrer(): Promise<void> {
		await tick();
		const cible =
			erreur !== null || succes || rien
				? zone
				: formDom?.querySelector<HTMLElement>('[aria-invalid="true"]');
		cible?.focus();
		cible?.scrollIntoView({ block: 'center' });
	}

	async function enregistrer(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		if (enCours || !peutModifier) return;
		tente = true;
		erreur = null;
		succes = false;
		rien = false;
		const actuelles = $state.snapshot(lignes);
		if (diagnostiquerComptes(actuelles).length > 0) {
			await montrer();
			return;
		}
		if (!comptesChanges(avant, actuelles)) {
			rien = true;
			await montrer();
			return;
		}
		enCours = true;
		try {
			const rendue = await modifierComptesBancaires(
				api,
				cabinet,
				dossier,
				tiers,
				corpsComptes(actuelles)
			);
			lues = rendue;
			lignes = lignesComptes(rendue.comptes);
			avant = lignesComptes(rendue.comptes);
			tente = false;
			succes = true;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
		await montrer();
	}
</script>

<section aria-labelledby="titre-comptes-bancaires">
	<h2 id="titre-comptes-bancaires">Coordonnées bancaires</h2>

	{#if initial === null || (!initial.ok && initial.erreur.statut === 403)}
		<p class="aide">
			Les coordonnées bancaires ne sont pas accessibles à votre rôle : le serveur ne les rend pas.
		</p>
	{:else if !initial.ok}
		<div class="message message-erreur" role="alert">
			<p>
				Les coordonnées bancaires n’ont pas pu être chargées. {messageTiers(
					initial.erreur,
					'comptes'
				)}
			</p>
		</div>
	{:else}
		{#if lues}
			<AvertissementsTiers
				avertissements={lues.avertissements}
				typesIdentifiants={typesBancaires}
				{cabinet}
				{dossier}
			/>
		{/if}
		<p class="aide">
			Toute modification est journalisée et alerte les administrateurs du cabinet. Un numéro porté
			par un autre tiers est signalé, jamais bloqué.
		</p>
		<div bind:this={zone} tabindex="-1" aria-live="polite">
			{#if erreur}
				<div class="message message-erreur" role="alert">
					<p>Les coordonnées n’ont pas été enregistrées. {messageTiers(erreur, 'comptes')}</p>
				</div>
			{/if}
			{#if succes}
				<div class="message message-succes" role="status">
					<p>Coordonnées bancaires enregistrées.</p>
				</div>
			{/if}
			{#if rien}
				<div class="message message-avertissement" role="status">
					<p>Aucune modification à enregistrer.</p>
				</div>
			{/if}
		</div>

		<form bind:this={formDom} onsubmit={enregistrer} novalidate>
			<fieldset class="sans-cadre" disabled={!peutModifier || enCours}>
				{#if lignes.length === 0}<p>Aucune coordonnée bancaire.</p>{/if}
				{#each lignes as l, i (i)}
					<fieldset class="groupe">
						<legend>Coordonnée {i + 1}</legend>
						<div class="champ">
							<label for={`cb-type-${i}`}>Type</label>
							<select
								id={`cb-type-${i}`}
								required
								aria-describedby={decrit(`comptes:${i}:type`)}
								aria-invalid={messagesDe(`comptes:${i}:type`).length > 0}
								bind:value={l.type}
							>
								<option value="">Choisir…</option>
								{#each typesProposes(typesBancaires, l.type) as t (t.code)}
									<option value={t.code}>{libelleTypeIdentifiant(t.code, typesBancaires)}</option>
								{/each}
							</select>
							{#each messagesDe(`comptes:${i}:type`) as m (m)}
								<span id={idErreur(`comptes:${i}:type`)} class="erreur-champ" role="alert">
									{m}
								</span>
							{/each}
						</div>
						<div class="champ">
							<label for={`cb-numero-${i}`}>Numéro</label>
							<input
								id={`cb-numero-${i}`}
								type="text"
								autocomplete="off"
								required
								maxlength={BORNES.numero}
								aria-describedby={decrit(`comptes:${i}:numero`)}
								aria-invalid={messagesDe(`comptes:${i}:numero`).length > 0}
								bind:value={l.numero}
							/>
							{#each messagesDe(`comptes:${i}:numero`) as m (m)}
								<span id={idErreur(`comptes:${i}:numero`)} class="erreur-champ" role="alert">
									{m}
								</span>
							{/each}
						</div>
						<div class="champ">
							<label for={`cb-etab-${i}`}>Établissement (facultatif)</label>
							<input
								id={`cb-etab-${i}`}
								type="text"
								autocomplete="off"
								maxlength={BORNES.etablissement}
								aria-describedby={decrit(`comptes:${i}:etablissement`)}
								aria-invalid={messagesDe(`comptes:${i}:etablissement`).length > 0}
								bind:value={l.etablissement}
							/>
							{#each messagesDe(`comptes:${i}:etablissement`) as m (m)}
								<span id={idErreur(`comptes:${i}:etablissement`)} class="erreur-champ" role="alert">
									{m}
								</span>
							{/each}
						</div>
						<div class="champ">
							<label for={`cb-devise-${i}`}>Devise (facultative, trois lettres)</label>
							<input
								id={`cb-devise-${i}`}
								type="text"
								autocomplete="off"
								maxlength="3"
								aria-describedby={decrit(`comptes:${i}:devise`)}
								aria-invalid={messagesDe(`comptes:${i}:devise`).length > 0}
								bind:value={l.devise}
							/>
							{#each messagesDe(`comptes:${i}:devise`) as m (m)}
								<span id={idErreur(`comptes:${i}:devise`)} class="erreur-champ" role="alert">
									{m}
								</span>
							{/each}
						</div>
						<button
							type="button"
							class="bouton bouton-secondaire"
							onclick={() => lignes.splice(i, 1)}
						>
							Supprimer la coordonnée {i + 1}
						</button>
					</fieldset>
				{/each}
				{#each messagesDe('comptes') as m (m)}
					<span id={idErreur('comptes')} class="erreur-champ" role="alert">{m}</span>
				{/each}
				{#if peutModifier}
					{#if typesBancaires === null}
						<p class="aide">
							La liste des types de coordonnées n’a pas pu être lue (pack pays) : vous pouvez
							modifier ou retirer les coordonnées existantes, mais pas en ajouter. Rechargez la
							page.
						</p>
					{/if}
					<div class="barre-actions">
						<button
							type="button"
							class="bouton bouton-secondaire"
							disabled={typesBancaires === null || lignes.length >= BORNES.comptes}
							onclick={() => lignes.push(compteVide())}
						>
							Ajouter une coordonnée
						</button>
					</div>
				{/if}
			</fieldset>
			{#if peutModifier}
				<div class="barre-actions">
					<button type="submit" class="bouton" disabled={enCours}>
						{enCours ? 'Enregistrement…' : 'Enregistrer les coordonnées'}
					</button>
				</div>
			{/if}
		</form>
	{/if}
</section>

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}

	fieldset.sans-cadre {
		border: 0;
		margin: 0;
		padding: 0;
		min-width: 0;
	}
</style>
